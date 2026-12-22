//! Project ordered STEP chains into the operation's planar cutting chart.
use chipwise_geom::{BooleanOp, OffsetOptions, Point2, Region2, Seg2, plane2d::Contour2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

use super::{DirectedCurve, Operation, SurfaceTargets, geometry_without_chains, spec::Resolution};
use crate::spec::adaptive::{BOUNDARY_CONTAINMENT, BOUNDARY_OFFSET};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenClosure {
    #[default]
    Tangent,
    Closest,
    Parallel,
    /// A straight line from the chain's end back to its start completes it.
    Join,
}

const TOL: f64 = 1e-6;

/// A resolved planar selection in the receiving operation's cutting XY (mm).
/// The frame takes model points to this chart, including any indexing.
/// Fill the combined region, including its holes, even if a return overlaps
/// another ring. This does not describe stock remaining or cut coverage.
#[derive(Debug)]
pub struct OpenAreaBoundary {
    pub frame: crate::GeometryFrame,
    pub area: Region2,
    pub returns: Vec<ChainReturn>,
}

/// A projected open chain and the planner's return, before combining loops.
/// The chain index counts all resolved main chains, including closed ones.
/// Consecutive pairs through `end` are the directed selection, pairs from
/// `end` onward close to the first point (within 1e-6 mm). No inferred depth.
#[derive(Debug)]
pub struct ChainReturn {
    pub chain_index: usize,
    pub points: Vec<Point2>,
    pub end: usize,
}

pub(super) fn geometry(
    op: &Operation,
    templates: &[Value],
    surface: &SurfaceTargets<'_>,
    resolution: Resolution,
) -> Result<Value, String> {
    let targets = op.targets.as_ref().ok_or("Missing area targets.")?;
    // A chain completed by a line between its ends bounds an area like a loop.
    let joined = targets.open_closure == Some(OpenClosure::Join);
    let open = !joined && targets.chains.iter().any(|chain| !chain.closed);
    // With stock contours, closed chains outline what stands inside them.
    let stock = !targets.stock_chains.is_empty();
    if stock && open {
        return Err("With stock contours, pick closed loops or join the chain's ends.".into());
    }
    let mut original = op.clone();
    let base = original.targets.as_mut().unwrap();
    let floor_strategy = matches!(resolution, Resolution::Flat | Resolution::Roughing);
    let standalone = base.faces.is_empty()
        && base.features.is_empty()
        && base.edges.is_empty()
        && base.filter.is_none();
    // A rim's edges also border the face above it, which is not its floor.
    let floors = if floor_strategy && standalone && !joined && !stock {
        matching_floors(surface, &base.chains)?
    } else {
        Vec::new()
    };
    // Closed chains that name no floor bound the automatic roughing: it
    // clears the stock inside them down to the part, as a machining boundary.
    if floor_strategy && standalone {
        base.faces.clone_from(&floors);
    }
    base.chains.clear();
    base.stock_chains.clear();
    let mut geometry = if matches!(resolution, Resolution::Facing | Resolution::Flat)
        && (!base.faces.is_empty() || !base.features.is_empty())
    {
        super::feature_chains::face_contact_geometry(&original, templates, surface)?
    } else {
        geometry_without_chains(&original, templates, surface)?
    };
    // A standalone trim naming a complete floor retains its open-mouth
    // classification. A separate chain attached to a face is a limit,
    // even if the same edges also happen to bound the face today.
    let authored_boundary_rule = resolution == Resolution::Roughing
        && [BOUNDARY_CONTAINMENT, BOUNDARY_OFFSET]
            .iter()
            .any(|key| op.overrides.get(*key).is_some_and(|value| !value.is_null()));
    let same_floor = !authored_boundary_rule && !open && !floors.is_empty() && {
        let selected: BTreeSet<_> = geometry["target_faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        selected == floors.into_iter().collect()
    };
    if same_floor {
        for chain in &targets.chains {
            surface.part.resolve_chain(chain)?;
        }
    } else {
        let closure = targets.open_closure.unwrap_or_default();
        let mut returns = Vec::new();
        let mut selected = || {
            project_region(
                surface,
                &targets.chains,
                closure,
                surface.boundary.as_ref().map(|_| &mut returns),
            )
        };
        let area = if stock {
            let outer = region(surface, &targets.stock_chains, closure)?;
            if targets.chains.is_empty() {
                outer
            } else {
                outer
                    .boolean(
                        &selected()?,
                        BooleanOp::Difference,
                        OffsetOptions { tolerance_mm: TOL },
                    )
                    .map_err(|e| e.to_string())?
                    .region
            }
        } else {
            selected()?
        };
        if let Some(capture) = &surface.boundary
            && !returns.is_empty()
        {
            let frame = crate::GeometryFrame {
                rotation: serde_json::from_value(surface.setup["rotation"].clone())
                    .map_err(|e| e.to_string())?,
                origin_model: serde_json::from_value(surface.setup["origin_model"].clone())
                    .map_err(|e| e.to_string())?,
            };
            capture
                .area
                .set(OpenAreaBoundary {
                    frame,
                    area: area.clone(),
                    returns,
                })
                .map_err(|_| "Several boundaries resolved for the same operation.")?;
        }
        restrict(
            &mut geometry,
            &area,
            resolution,
            open.then_some(surface.setup),
        )?;
    }
    geometry["resolved_chains"] = json!(targets.chains);
    // Every requested boundary has resolved. An unavailable contact trim
    // does not prevent this operation donating its explicitly authored chains.
    geometry
        .as_object_mut()
        .unwrap()
        .remove("chain_resolution_error");
    if stock {
        geometry["resolved_stock_chains"] = json!(targets.stock_chains);
    }
    Ok(geometry)
}

// Infer depth only when the selection names all the trimming loops of a
// qualified floor. The rim at the top of a pocket does not establish its bottom.
fn matching_floors(
    surface: &SurfaceTargets<'_>,
    chains: &[crate::GeometryChain],
) -> Result<Vec<u64>, String> {
    let rotation: [[f64; 3]; 3] = serde_json::from_value(surface.setup["rotation"].clone())
        .map_err(|e| format!("Setup rotation: {e}"))?;
    let ids = |chain: &crate::GeometryChain| chain.edges.iter().cloned().collect::<BTreeSet<_>>();
    let wanted: BTreeSet<_> = chains.iter().map(ids).collect();
    let wanted_edges: BTreeSet<_> = chains
        .iter()
        .flat_map(|c| &c.edges)
        .filter_map(|e| e.strip_prefix("edge-")?.parse::<u64>().ok())
        .collect();
    let open = chains.iter().any(|c| !c.closed);
    let mut matched = BTreeSet::new();
    let mut faces = Vec::new();
    for face in surface.part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(id) = face["id"].as_u64() else {
            continue;
        };
        let Ok(n) = serde_json::from_value::<[f64; 3]>(face["direction"].clone()) else {
            continue;
        };
        if face["kind"] != "plane"
            || n.iter().zip(rotation[2]).map(|(a, b)| a * b).sum::<f64>() < 0.999999
        {
            continue;
        }
        let wires = &surface.part.mesh["face_wires"][id as usize];
        if open {
            let edges: BTreeSet<_> = wires
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|wire| wire.as_array().into_iter().flatten())
                .filter_map(|coedge| coedge[0].as_u64())
                .collect();
            if wanted_edges.is_subset(&edges) {
                faces.push(id);
            }
            continue;
        }
        let first_edge = wires[0][0][0].as_u64();
        if !first_edge.is_some_and(|id| wanted_edges.contains(&id)) {
            continue;
        }
        let Ok(rings) = surface.part.face_chains(id as usize) else {
            continue;
        };
        let key: BTreeSet<_> = rings.iter().map(ids).collect();
        if !key.is_empty() && key.is_subset(&wanted) {
            if !key.is_disjoint(&matched) {
                return Err(
                    "Several floor faces share these chains. Pick the intended floor face.".into(),
                );
            }
            matched.extend(key);
            faces.push(id);
        }
    }
    if open {
        return if faces.len() <= 1 {
            Ok(faces)
        } else {
            Err("Several floors share the open chain. Pick the intended pocket floor.".into())
        };
    }
    Ok(if matched == wanted { faces } else { Vec::new() })
}

impl crate::Part {
    /// A closed override loop in the selected operation chart. Finishing
    /// and adaptive roughing use the same placed curves as picked areas.
    pub fn machining_loop(
        &self,
        edges: &[String],
        frame: crate::engine::OperationFrame,
        finish_mm: f64,
    ) -> Result<Contour2, String> {
        let chart = frame.frame.inverse();
        let map = |p| {
            chart
                .apply_point(chipwise_geom::PointIn::new(
                    chipwise_geom::Point3::from_array(p),
                ))
                .into_inner()
                .to_array()
        };
        let chain = self.geometry_chain(edges, false)?;
        if !chain.closed {
            return Err("A machining limit needs a closed edge loop.".into());
        }
        if self.model.is_some() {
            return crate::region::Source::new(self)?
                .route(&chain, None)?
                .planar(&map, crate::region::Projection::new(None, finish_mm)?);
        }
        projected_contour(
            self.resolve_curve(&chain)?.in_frame(&map),
            &Value::Null,
            OpenClosure::Join,
            None,
            || {},
            |_, _| {},
        )
    }
}

/// Resolve each STEP chain in its part frame and transform it to the setup
/// frame. From `projected_contour` onward, only the directed geometry and
/// the stock closure rule matter. Assemble all contours together so an inner
/// loop excludes its island from the filled cutting area.
pub(super) fn region(
    surface: &SurfaceTargets<'_>,
    chains: &[crate::GeometryChain],
    method: OpenClosure,
) -> Result<Region2, String> {
    project_region(surface, chains, method, None)
}

fn project_region(
    surface: &SurfaceTargets<'_>,
    chains: &[crate::GeometryChain],
    method: OpenClosure,
    mut returns: Option<&mut Vec<ChainReturn>>,
) -> Result<Region2, String> {
    let project = crate::plan::setup_transform(surface.setup)?;
    let source = surface
        .part
        .model
        .as_ref()
        .map(|_| crate::region::Source::new(surface.part))
        .transpose()?;
    let mut contours = Vec::new();
    for (chain_index, chain) in chains.iter().enumerate() {
        let mut curve = surface.part.resolve_curve(chain)?;
        let mut tangent = None;
        if let Some(source) = &source {
            let route = source.route(chain, None)?;
            let projection = crate::region::Projection::new(None, surface.finish_mm)?;
            if chain.closed {
                contours.push(route.planar(&project, projection)?);
                continue;
            }
            if matches!(method, OpenClosure::Tangent | OpenClosure::Parallel) {
                tangent = Some(route.directions(&project)?);
            }
            curve.points = route
                .bounded(projection)?
                .into_iter()
                .map(|p| p.to_array())
                .collect();
        }
        let curve = curve.in_frame(&project);
        let capture = surface.boundary.filter(|_| returns.is_some());
        contours.push(projected_contour(
            curve,
            &surface.setup["stock"],
            method,
            tangent,
            || {
                if let Some(capture) = capture {
                    capture.tie.set(Some(chain_index));
                }
            },
            |points, end| {
                if let Some(out) = &mut returns {
                    out.push(ChainReturn {
                        chain_index,
                        points,
                        end,
                    });
                }
            },
        )?);
    }
    Region2::from_contours(contours, TOL)
        .map_err(|e| format!("Invalid or intersecting selected area loops: {e}"))
}

fn projected_contour(
    curve: DirectedCurve,
    stock: &Value,
    method: OpenClosure,
    tangent: Option<[Point2; 2]>,
    tie: impl Fn(),
    record: impl FnOnce(Vec<Point2>, usize),
) -> Result<Contour2, String> {
    let mut points: Vec<_> = curve
        .points
        .into_iter()
        .map(|[x, y, _]| Point2::new(x, y))
        .collect();
    points.dedup_by(|a, b| a.distance(*b) < TOL);
    let picked = points.len();
    if !curve.closed && method == OpenClosure::Join {
        let start = points[0];
        points.push(start);
    } else if !curve.closed {
        let stock: crate::Bounds = serde_json::from_value(stock.clone())
            .map_err(|_| "Open pocket closure requires setup stock bounds.")?;
        close_to_stock(&mut points, stock, method, tangent, tie)?;
    }
    let ring = contour(&points)?;
    if !curve.closed {
        record(points, picked - 1);
    }
    Ok(ring)
}

fn restrict(
    geometry: &mut Value,
    area: &Region2,
    resolution: Resolution,
    open_setup: Option<&Value>,
) -> Result<(), String> {
    if resolution == Resolution::Roughing {
        // What the boundary limits, before it is limited.
        let within = |existing: &Value| -> Result<Option<Region2>, String> {
            if existing.is_null() {
                return Ok(None);
            }
            let old: Region2 =
                serde_json::from_value(existing.clone()).map_err(|e| e.to_string())?;
            Ok(Some(match open_setup {
                Some(setup) => {
                    super::roughing::extend_open_mouth(old, setup).map_err(|e| e.to_string())?
                }
                None => old,
            }))
        };
        let intersect = |existing: &Value| -> Result<Region2, String> {
            let Some(old) = within(existing)? else {
                return Ok(area.clone());
            };
            Ok(old
                .boolean(
                    area,
                    BooleanOp::Intersection,
                    OffsetOptions { tolerance_mm: TOL },
                )
                .map_err(|e| e.to_string())?
                .region)
        };
        // The boundary as picked, for the planner to move by the tool
        // containment and offset once it has a tool.
        geometry["machining_boundary"] = json!({
            "area": area,
            "roughing_region": within(&geometry["roughing_region"])?,
        });
        let region = intersect(&geometry["roughing_region"])?;
        // The cutter and offset can make this provisional overlap larger or
        // smaller. The planner checks the effective boundary after sizing it.
        // An explicit machining boundary also limits an open floor's approach.
        geometry["chain_bounded_roughing"] = json!(true);
        geometry["roughing_region"] = json!(region);
    } else {
        geometry["area_region"] = json!(area);
    }
    if let Some(regions) = geometry["regions"].as_array_mut() {
        for region in regions {
            restrict(region, area, resolution, open_setup)?;
        }
    }
    Ok(())
}

fn contour(points: &[Point2]) -> Result<Contour2, String> {
    if points.len() < 4 || points[0].distance(*points.last().unwrap()) > TOL {
        return Err("The selected chain needs a closed, nonzero projected area.".into());
    }
    Contour2::new(
        points
            .windows(2)
            .map(|p| Seg2::Line {
                from: p[0],
                to: p[1],
            })
            .collect(),
        true,
        TOL,
    )
    .map_err(|e| format!("Invalid projected chain: {e}"))
}

// Station runs counterclockwise along the setup stock rectangle. Traversing
// that perimeter counterclockwise keeps stock on the left of each segment.
fn close_to_stock(
    points: &mut Vec<Point2>,
    stock: crate::Bounds,
    method: OpenClosure,
    tangent: Option<[Point2; 2]>,
    tie: impl Fn(),
) -> Result<(), String> {
    if points.len() < 2 {
        return Err("Open pocket has no projected length.".into());
    }
    let min = Point2::new(stock.min[0], stock.min[1]);
    let max = Point2::new(stock.max[0], stock.max[1]);
    let corners = [
        min,
        Point2::new(max.x, min.y),
        max,
        Point2::new(min.x, max.y),
    ];
    if max.x <= min.x
        || max.y <= min.y
        || points.iter().any(|p| {
            p.x < min.x - TOL || p.y < min.y - TOL || p.x > max.x + TOL || p.y > max.y + TOL
        })
    {
        return Err("Open pocket must lie within a nonempty stock rectangle.".into());
    }
    let last = points.len() - 1;
    let directions = tangent.unwrap_or_else(|| {
        [
            (points[0] - points[1]).normalize(),
            (points[last] - points[last - 1]).normalize(),
        ]
    });
    let ends = [points[0], points[last]];
    let hits = |dirs: [Point2; 2]| -> Result<[(f64, Point2); 2], String> {
        let hit = |p: Point2, d: Point2| {
            let mut candidates = Vec::new();
            for side in 0..4 {
                let a = corners[side];
                let edge = corners[(side + 1) % 4] - a;
                // Only outward crossings, including one at an endpoint already on the stock.
                let cross = d.perp_dot(edge);
                if cross <= TOL {
                    continue;
                }
                let t = (a - p).perp_dot(edge) / cross;
                let u = (a - p).perp_dot(d) / cross;
                if t >= -TOL && (-TOL..=1. + TOL).contains(&u) {
                    candidates.push((
                        t,
                        (
                            (side as f64 + u.clamp(0., 1.)) % 4.,
                            a + edge * u.clamp(0., 1.),
                        ),
                    ));
                }
            }
            candidates
                .into_iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, x)| x)
                .ok_or_else(|| "The open pocket extension misses the stock perimeter.".to_owned())
        };
        Ok([hit(ends[0], dirs[0])?, hit(ends[1], dirs[1])?])
    };
    let route =
        |[(start_s, start), (end_s, end)]: [(f64, Point2); 2]| -> Result<Vec<Point2>, String> {
            if start.distance(end) < TOL {
                return Err(
                    "Both open ends reach the same stock point; choose another closure.".into(),
                );
            }
            let mut closed = points.clone();
            closed.push(end);
            let walk = (start_s - end_s).rem_euclid(4.);
            for i in 1..=4 {
                let s = end_s.floor() + f64::from(i);
                if s - end_s < walk - TOL {
                    closed.push(corners[(s as usize) % 4]);
                }
            }
            closed.push(start);
            closed.push(points[0]);
            closed.dedup_by(|a, b| a.distance(*b) < TOL);
            let ring = contour(&closed)?;
            if ring.signed_area() <= TOL || Region2::from_contours(vec![ring], TOL).is_err() {
                return Err("The open chain crosses its proposed stock closure; change its route or closure method.".into());
            }
            Ok(closed)
        };
    let closed = match method {
        OpenClosure::Tangent => route(hits(directions)?)?,
        OpenClosure::Closest => {
            let closest = |p: Point2| -> Result<Point2, String> {
                let mut sides = [
                    (p.y - min.y, -Point2::Y),
                    (max.x - p.x, Point2::X),
                    (max.y - p.y, Point2::Y),
                    (p.x - min.x, -Point2::X),
                ];
                sides.sort_by(|a, b| a.0.total_cmp(&b.0));
                if (sides[1].0 - sides[0].0).abs() < TOL && sides[0].0 > TOL {
                    tie();
                    return Err("Two stock sides are equally close; choose tangent closure or change the chain.".into());
                }
                Ok(sides[0].1)
            };
            route(hits([closest(ends[0])?, closest(ends[1])?])?)?
        }
        // Joining the ends needs no stock; `projected_contour` does it first.
        OpenClosure::Join => {
            let mut joined = points.clone();
            joined.push(points[0]);
            joined
        }
        OpenClosure::Parallel => match route(hits(directions)?) {
            Ok(closed) => closed,
            Err(_) => {
                let d = (directions[0] + directions[1]).try_normalize().ok_or(
                    "Open ends face opposite ways; a parallel stock extension is ambiguous.",
                )?;
                route(hits([d, d])?)?
            }
        },
    };
    *points = closed;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::OpKind;
    use crate::{Bounds, Job, OperationTargets, Planner, Workholding, analyse_step};
    use chipwise_toolpath::{MoveKind, Span};

    fn blank() -> Bounds {
        Bounds {
            min: [0.; 3],
            max: [10., 10., 2.],
        }
    }

    #[test]
    fn area_projects_a_directed_curve_that_a_planar_guide_refuses() {
        let curve = DirectedCurve {
            points: vec![[0., 0., 0.], [4., 0., 1.], [0., 3., 0.], [0., 0., 0.]],
            closed: true,
        };
        assert!(curve.planar_profile().is_err());
        let projected = projected_contour(
            curve,
            &Value::Null,
            OpenClosure::Tangent,
            None,
            || {},
            |_, _| {},
        )
        .unwrap();
        assert_eq!(projected.signed_area(), 6.);
    }

    #[test]
    fn flush_picked_edge_is_never_counted_as_return() {
        let curve = DirectedCurve {
            points: vec![[0., 0., 0.], [4., 0., 0.], [4., 7., 0.]],
            closed: false,
        };
        let mut added = Vec::new();
        let area = projected_contour(
            curve,
            &json!(blank()),
            OpenClosure::Tangent,
            None,
            || panic!(),
            |points, end| {
                assert_eq!(end, 2);
                added = points[end..].to_vec();
            },
        )
        .unwrap();
        assert_eq!(area.signed_area(), 40.);
        assert_eq!(
            added,
            vec![
                Point2::new(4., 7.),
                Point2::new(4., 10.),
                Point2::new(0., 10.),
                Point2::ZERO
            ]
        );
    }

    #[test]
    fn open_area_closes_to_stock_and_respects_material_side() {
        let path = vec![
            Point2::new(2., 4.),
            Point2::new(5., 4.),
            Point2::new(5., 7.),
            Point2::new(2., 7.),
        ];
        for method in [
            OpenClosure::Tangent,
            OpenClosure::Closest,
            OpenClosure::Parallel,
        ] {
            for reversed in [false, true] {
                let mut points = path.clone();
                if reversed {
                    points.reverse();
                }
                close_to_stock(&mut points, blank(), method, None, || {}).unwrap();
                let region = Region2::from_contours(vec![contour(&points).unwrap()], TOL).unwrap();
                assert_eq!(region.signed_clearance(Point2::new(3., 5.)) > 0., !reversed);
                assert_eq!(region.signed_clearance(Point2::new(8., 5.)) > 0., reversed);
            }
        }
    }

    #[test]
    fn joining_the_ends_completes_an_open_chain_without_stock() {
        let curve = DirectedCurve {
            points: vec![[0., 0., 0.], [4., 0., 0.], [4., 3., 0.]],
            closed: false,
        };
        let joined = projected_contour(
            curve,
            &Value::Null,
            OpenClosure::Join,
            None,
            || {},
            |_, _| {},
        )
        .unwrap();
        assert_eq!(joined.signed_area().abs(), 6.);
    }

    #[test]
    fn intersecting_tangents_need_a_different_open_pocket_closure() {
        let original = vec![
            Point2::new(4., 4.),
            Point2::new(6., 2.),
            Point2::new(8., 5.),
            Point2::new(6., 8.),
            Point2::new(4., 6.),
        ];
        let mut tangent = original.clone();
        assert!(close_to_stock(&mut tangent, blank(), OpenClosure::Tangent, None, || {}).is_err());
        let mut closest = original.clone();
        assert!(
            close_to_stock(&mut closest, blank(), OpenClosure::Closest, None, || {})
                .unwrap_err()
                .contains("equally close")
        );
        let mut parallel = original;
        close_to_stock(&mut parallel, blank(), OpenClosure::Parallel, None, || {}).unwrap();
        let area = Region2::from_contours(vec![contour(&parallel).unwrap()], TOL).unwrap();
        assert!(area.signed_clearance(Point2::new(1., 5.)) > 0.);
        assert!(area.signed_clearance(Point2::new(1., 2.)) < 0.);
    }

    #[test]
    fn the_same_rim_can_name_a_floor_or_independently_exclude_the_bore() {
        let mut part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/blind-hole.step"
        ))
        .unwrap();
        let setup = json!({"rotation":[[1,0,0],[0,1,0],[0,0,1]], "origin_model":[0,0,0], "stock":part.bbox});
        let mut chains = part.face_chains(2).unwrap();
        assert_eq!(chains.len(), 2);
        // Keep the native edge and change the visual approximation only.
        let bore = part.chain_steps(&chains[1]).unwrap()[0].0;
        let samples = part.mesh["edges"][bore].as_array_mut().unwrap();
        let last = samples.len() / 3 - 1;
        let mut index = 0;
        samples.retain(|_| {
            let point = index / 3;
            index += 1;
            point == last || point % 2 == 0
        });
        let surface = SurfaceTargets::new(&part, &setup);
        for reverse in [false, true] {
            if reverse {
                chains.reverse();
                for wire in &mut chains {
                    wire.reversed = !wire.reversed;
                }
            }
            for (face, offset) in [(false, false), (true, false), (false, true)] {
                let mut op = Operation {
                    targets: Some(OperationTargets {
                        faces: if face { vec![2] } else { Vec::new() },
                        chains: chains.clone(),
                        ..Default::default()
                    }),
                    ..Operation::new(OpKind::Roughing)
                };
                if offset {
                    op.overrides.insert(BOUNDARY_OFFSET.into(), json!(0.125));
                }
                let resolved = geometry(&op, &[], &surface, Resolution::Roughing).unwrap();
                assert_eq!(resolved["target_faces"], json!([2]));
                if face || offset {
                    let boundary: Region2 =
                        serde_json::from_value(resolved["machining_boundary"]["area"].clone())
                            .unwrap();
                    assert!((boundary.signed_clearance(Point2::ZERO) + 2.5).abs() < 1e-9);
                    assert!(boundary.signed_clearance(Point2::new(2.4999, 0.)) < 0.);
                    assert!(boundary.signed_clearance(Point2::new(2.5001, 0.)) > 0.);
                } else {
                    assert!(resolved.get("machining_boundary").is_none());
                    let area: Region2 =
                        serde_json::from_value(resolved["roughing_region"].clone()).unwrap();
                    assert!(area.signed_clearance(Point2::ZERO) > 2.5);
                }
            }
        }
    }

    #[test]
    fn closed_roughing_chain_without_floor_bounds_automatic_roughing() {
        let sample = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(sample).unwrap();
        // The cube's underside is a closed loop projected in XY. None of its
        // edges belongs to an upward-facing floor in this setup.
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["centroid"][2]
                    .as_f64()
                    .is_some_and(|z| (z - part.bbox.min[2]).abs() < TOL)
            })
            .unwrap();
        let chains = part
            .face_chains(face["id"].as_u64().unwrap() as usize)
            .unwrap();
        let setup = json!({"rotation":[[1,0,0],[0,1,0],[0,0,1]], "origin_model":[0,0,0], "stock":part.bbox});
        let surface = SurfaceTargets::new(&part, &setup);
        let templates = [json!({"kind":crate::spec::targets::ROUGHING,"floor_z":-500.})];
        let op = Operation {
            targets: Some(OperationTargets {
                chains,
                ..Default::default()
            }),
            ..Operation::new(OpKind::Roughing)
        };
        let geometry = geometry(&op, &templates, &surface, Resolution::Roughing).unwrap();
        assert_eq!(geometry["floor_z"], -500.);
        assert_eq!(geometry["chain_bounded_roughing"], true);
        let region: Region2 = serde_json::from_value(geometry["roughing_region"].clone()).unwrap();
        let [x0, y0, _] = part.bbox.min;
        let [x1, y1, _] = part.bbox.max;
        let middle = Point2::new((x0 + x1) / 2., (y0 + y1) / 2.);
        assert!(region.signed_clearance(middle) > 0.);
        assert!(region.signed_clearance(Point2::new(x1 + 1., middle.y)) < 0.);
    }

    #[test]
    fn a_facing_boundary_preserves_the_independently_picked_level() {
        let part = analyse_step(include_bytes!(
            "../../../../cam/fixtures/coupons/slots.step"
        ))
        .unwrap();
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| {
                face["direction"][2] == 1.0
                    && (face["centroid"][2].as_f64().unwrap() - (part.bbox.max[2] - 4.0)).abs()
                        < TOL
            })
            .unwrap();
        let id = face["id"].as_u64().unwrap();
        let setup = json!({"rotation":[[1,0,0],[0,1,0],[0,0,1]], "origin_model":[0,0,0], "stock":part.bbox});
        let surface = SurfaceTargets::new(&part, &setup);
        let templates =
            [json!({"kind":OpKind::Facing, "floor_z":part.bbox.max[2],"target_faces":[]})];
        let op = Operation {
            targets: Some(OperationTargets {
                faces: vec![id],
                chains: part.face_chains(id as usize).unwrap(),
                ..Default::default()
            }),
            ..Operation::new(OpKind::Facing)
        };
        let target = geometry(&op, &templates, &surface, Resolution::Facing).unwrap();
        assert_eq!(target["floor_z"], json!(part.bbox.max[2] - 4.0));
        assert_eq!(target["target_faces"], json!([id]));
        assert!(!target["stand_off_points"].as_array().unwrap().is_empty());
        let area: Region2 = serde_json::from_value(target["area_region"].clone()).unwrap();
        let face_at = &face["centroid"];
        assert!(
            area.signed_clearance(Point2::new(
                face_at[0].as_f64().unwrap(),
                face_at[1].as_f64().unwrap(),
            )) > 0.0
        );
    }

    #[test]
    fn facing_with_chain_limits_generated_cut_motion_to_selected_face() {
        let sample = include_bytes!("../../../../cam/fixtures/step-units/cube-mm.step");
        let part = analyse_step(sample).unwrap();
        let face = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                f["direction"][2].as_f64().is_some_and(|n| n > 0.999)
                    && f["centroid"][2]
                        .as_f64()
                        .is_some_and(|z| (z - part.bbox.max[2]).abs() < TOL)
            })
            .unwrap();
        let chains = part
            .face_chains(face["id"].as_u64().unwrap() as usize)
            .unwrap();
        let mut planner = Planner::default();
        let mut job = planner
            .plan_preview_with_registry(
                &part,
                crate::Planner::default()
                    .with_suggested_setups(
                        &part,
                        Job {
                            workholding: Some(Workholding::None),
                            ..Job::default()
                        },
                    )
                    .unwrap(),
                &crate::engine::NextRegistry::default(),
            )
            .unwrap()
            .job;
        let setup = job.setups[0].id.clone();
        for op in &mut job.operations {
            op.enabled = false;
        }
        let params = serde_json::from_value(json!({"tool":"em10","stepover_mm":2.0})).unwrap();
        let id = job
            .add_operation(
                crate::spec::targets::FACING.as_str(),
                &setup,
                OperationTargets {
                    chains,
                    ..Default::default()
                },
                None,
                params,
            )
            .unwrap();
        let planned = planner.plan_preview(&part, job).unwrap();
        let path = planned
            .programs
            .iter()
            .flat_map(|p| &p.toolpaths)
            .find(|p| p.op.0 == id)
            .unwrap_or_else(|| panic!("Missing facing motion: {:?}", planned.operation_outcomes));
        let mut cuts = 0;
        let mut ramps = 0;
        for span in &path.spans {
            if let Span::ConstantAxis { moves, .. } = span {
                // Entries run in from outside the stock; the cut stays inside.
                for m in moves.iter().filter(|m| m.kind == MoveKind::Cut) {
                    for p in [m.curve.start(), m.curve.end()] {
                        assert!(
                            p.x >= part.bbox.min[0] + 5. - 0.03
                                && p.x <= part.bbox.max[0] - 5. + 0.03,
                            "{p:?}"
                        );
                        assert!(
                            p.y >= part.bbox.min[1] + 5. - 0.03
                                && p.y <= part.bbox.max[1] - 5. + 0.03,
                            "{p:?}"
                        );
                    }
                    cuts += 1;
                }
                ramps += moves.iter().filter(|m| m.kind == MoveKind::Ramp).count();
            }
        }
        assert!(cuts > 1);
        assert!(
            ramps > 0,
            "rows trimmed inside the blank need an entry move"
        );
    }
}
