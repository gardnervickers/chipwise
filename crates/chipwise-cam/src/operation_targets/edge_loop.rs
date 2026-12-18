//! Stitch picked STEP edges by B-rep vertex identity in the part frame.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::DirectedCurve;
use crate::Part;

/// A connected path on the part. The default direction starts at the
/// lowest-numbered endpoint (lowest vertex, then edge, for a closed loop).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryChain {
    pub edges: Vec<String>,
    pub closed: bool,
    #[serde(default)]
    pub reversed: bool,
    /// Picks explicitly pinned while editing the connected route.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waypoints: Vec<String>,
    /// Flip the consuming contour's effective cutter side, including an inherited side.
    #[serde(
        rename = "flipSide",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub flip_side: bool,
    #[serde(rename = "startExtension", default, skip_serializing_if = "is_zero")]
    pub start_extension: f64,
    #[serde(rename = "endExtension", default, skip_serializing_if = "is_zero")]
    pub end_extension: f64,
    /// The cutter's side of this chain, over the operation's side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<ChainSide>,
    /// Signed distance in mm by which the guide moves before the cutter
    /// keeps its side. On a side, positive moves the guide toward the
    /// cutter. On the chain, positive moves it outside a closed loop and
    /// left along an open one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: f64,
}

/// Where the cutter runs on one chain. On an open chain, inside is left
/// and outside is right along the chain's direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChainSide {
    Inside,
    Outside,
    On,
}

impl ChainSide {
    pub(crate) fn opposite(self) -> Self {
        match self {
            Self::Inside => Self::Outside,
            Self::Outside => Self::Inside,
            Self::On => Self::On,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inside => "inside",
            Self::Outside => "outside",
            Self::On => "on",
        }
    }
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

impl GeometryChain {
    pub fn has_extensions(&self) -> bool {
        self.start_extension != 0.0 || self.end_extension != 0.0
    }

    /// Whether the chain authors its own cutter side or offset.
    pub fn has_placement(&self) -> bool {
        self.side.is_some() || self.offset != 0.0 || self.flip_side
    }

    pub(super) fn validate_placement(&self) -> Result<(), String> {
        if !self.offset.is_finite() {
            return Err("A chain offset must be a finite distance in mm.".into());
        }
        if self.offset != 0.0 && self.side.is_none() {
            return Err("Choose the cutter side of a chain before offsetting it.".into());
        }
        Ok(())
    }

    fn validate_extensions(&self) -> Result<(), String> {
        if [self.start_extension, self.end_extension]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return Err("Chain extensions must be finite, nonnegative distances in mm.".into());
        }
        if self.closed && self.has_extensions() {
            return Err("A closed chain has no ends to extend.".into());
        }
        Ok(())
    }

    /// Extend the already-directed guide once at each requested end by its
    /// endpoint segment tangent. Matching the original wall/rim precedes this step.
    pub fn extend_ends(&self, points: &mut Vec<[f64; 3]>) -> Result<(), String> {
        self.validate_extensions()?;
        if !self.has_extensions() {
            return Ok(());
        }
        if points.len() < 2 {
            return Err("An extension needs a guide with a resolved tangent.".into());
        }
        let endpoint = |end: [f64; 3],
                        near: Option<&[f64; 3]>,
                        length: f64|
         -> Result<Option<[f64; 3]>, String> {
            if length == 0.0 {
                return Ok(None);
            }
            let near = near.ok_or("The end of this guide has no resolved tangent.")?;
            let delta: [f64; 3] = std::array::from_fn(|i| end[i] - near[i]);
            let norm = chipwise_trig::hypot(chipwise_trig::hypot(delta[0], delta[1]), delta[2]);
            if !norm.is_finite() || norm == 0.0 {
                return Err("The end of this guide has no resolved tangent.".into());
            }
            let point: [f64; 3] = std::array::from_fn(|i| end[i] + delta[i] / norm * length);
            if !point.iter().all(|v| v.is_finite()) {
                return Err("Guide extension is outside the coordinate range.".into());
            }
            Ok(Some(point))
        };
        let first = points[0];
        let last = points[points.len() - 1];
        let start = endpoint(
            first,
            points.iter().find(|p| **p != first),
            self.start_extension,
        )?;
        let end = endpoint(
            last,
            points.iter().rev().find(|p| **p != last),
            self.end_extension,
        )?;
        if let Some(p) = start {
            points.insert(0, p);
        }
        if let Some(p) = end {
            points.push(p);
        }
        Ok(())
    }
}

const LOOP_HELP: &str = "Select the edges of one closed loop without branches or gaps.";
const CHAIN_HELP: &str = "Select one connected chain without gaps or branches.";

struct Walk {
    // Display edge ID and whether the walk traverses its native samples forwards.
    edges: Vec<(usize, bool)>,
    closed: bool,
    vertices: Vec<[f64; 3]>,
}

impl Walk {
    fn chain(&self, reversed: bool) -> GeometryChain {
        GeometryChain {
            edges: self
                .edges
                .iter()
                .map(|(id, _)| format!("edge-{id}"))
                .collect(),
            closed: self.closed,
            reversed,
            ..Default::default()
        }
    }
}

impl Part {
    /// Resolve unordered workbench IDs to one closed polyline, including its repeated start.
    pub fn edge_loop(&self, ids: &[String]) -> Result<Vec<[f64; 3]>, String> {
        let walk = self.walk_edges(ids, LOOP_HELP)?;
        if !walk.closed {
            return Err(LOOP_HELP.into());
        }
        Ok(walk.vertices)
    }

    /// Order a connected pick set and detect whether it is an open path or a cycle.
    pub fn geometry_chain(&self, ids: &[String], reversed: bool) -> Result<GeometryChain, String> {
        Ok(self.walk_edges(ids, CHAIN_HELP)?.chain(reversed))
    }

    /// Resolve a standalone edge in its native STEP sample direction.
    pub(super) fn native_edge_curve(
        &self,
        id: &str,
    ) -> Result<(GeometryChain, Vec<[f64; 3]>), String> {
        let index = id
            .strip_prefix("edge-")
            .unwrap_or(id)
            .parse::<usize>()
            .map_err(|_| "A picked edge has an invalid reference. Re-pick it.")?;
        let walk = self.walk_edges(&[format!("edge-{index}")], CHAIN_HELP)?;
        let reversed = !walk.edges[0].1;
        let chain = walk.chain(reversed);
        let mut points = walk.vertices;
        if reversed {
            points.reverse();
        }
        Ok((chain, points))
    }

    /// Split edge picks in authoring order at disconnected edges and closed
    /// loops. Topological vertices distinguish coincident but unrelated picks.
    pub(super) fn picked_edge_chains(&self, ids: &[String]) -> Result<Vec<GeometryChain>, String> {
        let mut result = Vec::new();
        let mut route = Vec::<String>::new();
        let mut vertices = BTreeSet::new();
        let mut start = 0;
        let mut end = 0;
        let mut first_forward = true;
        let push = |result: &mut Vec<_>, route: &[String], forward| -> Result<(), String> {
            if let Some(first) = route.first() {
                let walk = self.walk_edges(route, CHAIN_HELP)?;
                let id = first["edge-".len()..].parse::<usize>().unwrap();
                let native = walk.edges.iter().find(|&&(edge, _)| edge == id).unwrap().1;
                result.push(walk.chain(native != forward));
            }
            Ok(())
        };
        for id in ids {
            let id = id.strip_prefix("edge-").unwrap_or(id);
            let index = id
                .parse::<usize>()
                .ok()
                .filter(|n| id == n.to_string())
                .ok_or("A picked edge has an invalid reference. Re-pick it.")?;
            let [a, b] = <[usize; 2]>::deserialize(&self.mesh["edge_vertices"][index])
                .map_err(|_| "A picked edge has no STEP vertices. Re-pick it.")?;
            let key = format!("edge-{index}");
            if route.len() == 1
                && start != end
                && a != b
                && end != a
                && end != b
                && (start == a || start == b)
            {
                std::mem::swap(&mut start, &mut end);
                first_forward = !first_forward;
            }
            let next = if end == a {
                Some(b)
            } else if end == b {
                Some(a)
            } else {
                None
            };
            if !route.is_empty()
                && start != end
                && a != b
                && next.is_some_and(|v| v == start || !vertices.contains(&v))
            {
                end = next.unwrap();
                vertices.insert(end);
            } else {
                push(&mut result, &route, first_forward)?;
                route.clear();
                vertices.clear();
                start = a;
                end = b;
                first_forward = true;
                vertices.extend([a, b]);
            }
            route.push(key);
        }
        push(&mut result, &route, first_forward)?;
        Ok(result)
    }

    /// Return directed polyline vertices without silently accepting a changed open/closed shape.
    pub fn resolve_chain(&self, chain: &GeometryChain) -> Result<Vec<[f64; 3]>, String> {
        Ok(self.resolve_curve(chain)?.points)
    }

    /// STEP adapter: validate topology and resolve direction before handing
    /// samples to curve consumers. Keep the source chain for provenance.
    pub(super) fn resolve_curve(&self, chain: &GeometryChain) -> Result<DirectedCurve, String> {
        chain.validate_extensions()?;
        chain.validate_placement()?;
        if !chain.waypoints.is_empty() {
            let edges: BTreeSet<_> = chain.edges.iter().collect();
            let pins: BTreeSet<_> = chain.waypoints.iter().collect();
            if !pins.is_subset(&edges) || pins.len() != chain.waypoints.len() {
                return Err("A pinned edge is repeated or missing from the chain. Repair the chain's route.".into());
            }
        }
        let walk = self.walk_edges(&chain.edges, CHAIN_HELP)?;
        if walk.closed != chain.closed {
            return Err(
                "The selected edges do not have the requested open or closed topology.".into(),
            );
        }
        let mut points = walk.vertices;
        if chain.reversed {
            points.reverse();
        }
        Ok(DirectedCurve {
            points,
            closed: walk.closed,
        })
    }

    /// One face's complete trimming wires, outer first and then all holes.
    /// A full cylindrical side yields both physical rim wires. Its doubled
    /// parametric seam is interior in 3D. Refuse any unresolved boundary.
    pub fn face_chains(&self, face: usize) -> Result<Vec<GeometryChain>, String> {
        let wires = self
            .mesh
            .get("face_wires")
            .and_then(|v| v.as_array())
            .ok_or("Reimport the STEP part to pick its face trimming loops.")?;
        let raw = wires
            .get(face)
            .ok_or("A picked face is no longer in the model. Re-pick or remove it.")?;
        let wires = Vec::<Vec<(usize, bool)>>::deserialize(raw)
            .map_err(|_| "A picked face has an unresolved or unpickable trimming loop.")?;
        if wires.is_empty() {
            return Err("A picked face has no pickable trimming loops.".into());
        }
        wires
            .into_iter()
            .map(|wire| {
                let ids = wire
                    .iter()
                    .map(|(id, _)| format!("edge-{id}"))
                    .collect::<Vec<_>>();
                let walk = self.walk_edges(&ids, CHAIN_HELP)?;
                if !walk.closed {
                    return Err("A picked face has an open trimming loop.".into());
                }
                // Align the canonical walk to the use of its first edge on this face.
                let (first, forward) = walk.edges[0];
                let trim_forward = wire.iter().find(|(id, _)| *id == first).unwrap().1;
                Ok(walk.chain(forward != trim_forward))
            })
            .collect()
    }

    /// Display edge and native sample sense for each step of the canonical
    /// walk. Renumbering vertices can change both its start and direction.
    pub(crate) fn chain_steps(&self, chain: &GeometryChain) -> Option<Vec<(usize, bool)>> {
        let walk = self.walk_edges(&chain.edges, CHAIN_HELP).ok()?;
        (walk.closed == chain.closed).then_some(walk.edges)
    }

    fn walk_edges(&self, ids: &[String], invalid: &str) -> Result<Walk, String> {
        let mut segments = BTreeMap::new();
        let mut incidence = BTreeMap::<usize, Vec<usize>>::new();
        for id in ids {
            let index = id
                .strip_prefix("edge-")
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| id == &format!("edge-{n}"))
                .ok_or("A picked edge has an invalid reference. Re-pick it.")?;
            if segments.contains_key(&index) {
                return Err("A picked edge appears twice in this chain.".into());
            }
            let ends = <[usize; 2]>::deserialize(&self.mesh["edge_vertices"][index])
                .map_err(|_| {
                    "A picked edge is no longer in the model. Re-pick or remove the chain that uses it."
                        .to_owned()
                })?;
            let flat = Vec::<f64>::deserialize(&self.mesh["edges"][index])
                .map_err(|_| "A picked edge has no polyline.")?;
            let (points, tail) = flat.as_chunks::<3>();
            if !tail.is_empty() || points.len() < 2 || !flat.iter().all(|x| x.is_finite()) {
                return Err("A picked edge has an invalid polyline.".into());
            }
            for end in ends {
                incidence.entry(end).or_default().push(index);
            }
            segments.insert(index, (ends, points.to_vec()));
        }
        if incidence.values().any(|edges| edges.len() > 2) {
            return Err(invalid.into());
        }
        let endpoints: Vec<_> = incidence
            .iter()
            .filter(|(_, edges)| edges.len() == 1)
            .map(|(v, _)| *v)
            .collect();
        let (start, closed) = match endpoints.as_slice() {
            [] => (*incidence.keys().next().ok_or(invalid)?, true),
            [first, _] => (*first, false),
            _ => return Err(invalid.into()),
        };
        let mut cursor = start;
        let mut vertices = Vec::new();
        let mut edges = Vec::with_capacity(ids.len());
        while let Some(&next) = incidence[&cursor]
            .iter()
            .filter(|i| segments.contains_key(*i))
            .min()
        {
            let (ends, mut points) = segments.remove(&next).expect("indexed edge");
            let forward = ends[0] == cursor;
            if !forward {
                points.reverse();
            }
            cursor = if forward { ends[1] } else { ends[0] };
            if let Some(previous) = vertices.last() {
                if previous != &points[0] {
                    return Err(invalid.into());
                }
                vertices.extend_from_slice(&points[1..]);
            } else {
                vertices = points;
            }
            edges.push((next, forward));
        }
        if !segments.is_empty()
            || (closed
                && (cursor != start || vertices.len() < 4 || vertices.first() != vertices.last()))
        {
            return Err(invalid.into());
        }
        Ok(Walk {
            edges,
            closed,
            vertices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bounds;
    use serde_json::{Value, json};

    #[test]
    fn picks_join_in_part_coordinates_and_require_one_topologically_closed_loop() {
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({
                "edges":[[2,3,4,3,3,5],[3,4,5,3,3,5],[3,4,5,2,3,4],
                    [2,3,4,3,3,5,3,4,5,2,3,4],[3,4,5,2,3,4]],
                "edge_vertices":[[1,2],[3,2],[3,1],[4,4],[3,5]]
            }),
        };
        let pick = |indices: &[usize]| {
            part.edge_loop(
                &indices
                    .iter()
                    .map(|i| format!("edge-{i}"))
                    .collect::<Vec<_>>(),
            )
        };
        let expected = vec![[2., 3., 4.], [3., 3., 5.], [3., 4., 5.], [2., 3., 4.]];
        assert_eq!(pick(&[2, 0, 1]).unwrap(), expected);
        assert_eq!(pick(&[3]).unwrap(), expected);
        for ids in [
            &[][..],
            &[0, 2],
            &[0, 1, 4],
            &[0, 1, 2, 3],
            &[0, 1, 2, 2],
            &[71],
        ] {
            assert!(pick(ids).is_err(), "{ids:?}");
        }
    }

    #[test]
    fn open_closed_and_reversed_chain_picks_keep_topological_identity() {
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({
                "edges":[[1,0,0,0,0,0],[2,0,0,1,0,0],[1,0,0,1,1,0],
                         [0,0,0,1,1,0,2,0,0,0,0,0],[1,0,0,2,0,0]],
                "edge_vertices":[[1,0],[2,1],[1,3],[4,4],[8,9]]
            }),
        };
        let ids = |v: &[usize]| v.iter().map(|i| format!("edge-{i}")).collect::<Vec<_>>();
        let path = part.geometry_chain(&ids(&[1, 0]), false).unwrap();
        assert_eq!(path.edges, ids(&[0, 1]));
        assert!(!path.closed);
        let forward = vec![[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]];
        assert_eq!(part.resolve_chain(&path).unwrap(), forward);
        let reverse = GeometryChain {
            reversed: true,
            waypoints: ids(&[0]),
            ..path.clone()
        };
        assert_eq!(
            part.resolve_chain(&reverse).unwrap(),
            forward.into_iter().rev().collect::<Vec<_>>()
        );
        assert!(
            part.resolve_chain(&GeometryChain {
                closed: true,
                ..path.clone()
            })
            .is_err()
        );
        for pins in [ids(&[0, 0]), ids(&[2])] {
            let bad = GeometryChain {
                waypoints: pins,
                ..path.clone()
            };
            assert!(
                part.resolve_chain(&bad)
                    .unwrap_err()
                    .contains("pinned edge")
            );
        }
        let circle = part.geometry_chain(&ids(&[3]), true).unwrap();
        assert!(circle.closed);
        assert_eq!(part.resolve_chain(&circle).unwrap()[1], [2., 0., 0.]);
        for bad in [&[0, 1, 2][..], &[0, 4], &[0, 0], &[3, 0]] {
            assert!(part.geometry_chain(&ids(bad), false).is_err(), "{bad:?}");
        }
    }

    // A bad edge pick is refused by its cause, never by its native number:
    // the same cause on different edges reads the same, and no digit shows.
    #[test]
    fn malformed_duplicate_and_broken_edge_picks_are_refused_without_native_numbers() {
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({
                "edges":[[0,0,0,1,0,0],[1,0,0,2,0,0],[5,5,5]],
                "edge_vertices":[[0,1],[1,2],[2,3],[3,4]]
            }),
        };
        let refuse = |ids: &[&str]| {
            let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
            let error = part.geometry_chain(&ids, false).unwrap_err();
            assert!(
                !error.chars().any(|c| c.is_ascii_digit()),
                "{ids:?}: {error}"
            );
            assert!(!error.contains("edge-"), "{ids:?}: {error}");
            error
        };
        let valid = ["edge-0".to_owned(), "edge-1".to_owned()];
        part.geometry_chain(&valid, false).unwrap();
        let malformed: Vec<_> = [&["edge-x"][..], &["face-1"], &["edge-01"], &["edge-"]]
            .into_iter()
            .map(refuse)
            .collect();
        assert!(
            malformed.iter().all(|error| *error == malformed[0]),
            "{malformed:?}"
        );
        let twice = refuse(&["edge-0", "edge-0"]);
        assert_eq!(refuse(&["edge-1", "edge-0", "edge-1"]), twice);
        // Past the last edge, a single point, and vertices with no polyline.
        let causes = [
            malformed[0].clone(),
            twice,
            refuse(&["edge-1234"]),
            refuse(&["edge-2"]),
            refuse(&["edge-3"]),
        ];
        for (i, cause) in causes.iter().enumerate() {
            assert!(!causes[i + 1..].contains(cause), "{causes:?}");
        }
    }

    #[test]
    fn directed_guide_extensions_follow_each_endpoint_tangent() {
        let json = json!({"edges":["edge-1"],"closed":false});
        let mut chain: GeometryChain = serde_json::from_value(json).unwrap();
        assert_eq!(
            serde_json::to_value(&chain).unwrap().get("startExtension"),
            None
        );
        chain.start_extension = 5.0;
        chain.end_extension = 2.0;
        let mut points = vec![[0., 0., 0.], [0., 0., 0.], [0., 3., 4.], [1., 3., 4.]];
        chain.extend_ends(&mut points).unwrap();
        assert_eq!(points.first(), Some(&[0., -3., -4.]));
        assert_eq!(points.last(), Some(&[3., 3., 4.]));
        let mut reversed = vec![[1., 3., 4.], [0., 3., 4.], [0., 0., 0.]];
        chain.extend_ends(&mut reversed).unwrap();
        assert_eq!(reversed.first(), Some(&[6., 3., 4.]));
        let last = reversed.last().unwrap();
        assert!((last[1] + 1.2).abs() < 1e-14 && (last[2] + 1.6).abs() < 1e-14);
        chain.closed = true;
        assert!(chain.extend_ends(&mut points).is_err());
        chain.closed = false;
        let mut degenerate = vec![[0.; 3]; 2];
        assert!(chain.extend_ends(&mut degenerate).is_err());
        for value in [-1.0, f64::NAN, f64::INFINITY] {
            chain.end_extension = value;
            assert!(chain.extend_ends(&mut points).is_err());
        }
    }

    #[test]
    fn a_chain_side_and_signed_offset_round_trip_and_an_offset_needs_a_side() {
        let json =
            json!({"edges":["edge-1"],"closed":false,"reversed":true,"side":"on","offset":-1.5});
        let chain: GeometryChain = serde_json::from_value(json.clone()).unwrap();
        assert_eq!((chain.side, chain.offset), (Some(ChainSide::On), -1.5));
        assert_eq!(serde_json::to_value(&chain).unwrap(), json);
        let plain = json!({"edges":["edge-1"],"closed":false,"reversed":false});
        let chain: GeometryChain = serde_json::from_value(plain.clone()).unwrap();
        assert!(!chain.has_placement());
        assert_eq!(serde_json::to_value(&chain).unwrap(), plain);
        for bad in [json!({"side":"left"}), json!({"offset":"1"})] {
            let mut value = plain.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(serde_json::from_value::<GeometryChain>(value).is_err());
        }
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({"edges":[[0,0,0,1,0,0],[0,0,0,2,0,0]], "edge_vertices":[[1,0],[0,2]]}),
        };
        let mut chain = part.geometry_chain(&["edge-1".into()], false).unwrap();
        chain.offset = 1.0;
        assert!(part.resolve_chain(&chain).is_err());
        chain.side = Some(ChainSide::Outside);
        assert!(part.resolve_chain(&chain).is_ok());
        chain.offset = f64::INFINITY;
        assert!(part.resolve_chain(&chain).is_err());
    }

    #[test]
    fn face_wires_preserve_order_and_direction_and_refuse_incomplete_faces() {
        let part = Part {
            model: None,
            sha256: String::new(),
            bbox: Bounds {
                min: [0.; 3],
                max: [6.; 3],
            },
            analysis: Value::Null,
            mesh: json!({
                "edges":[[1,1,0,2,1,0,1,2,0,1,1,0],[0,0,0,5,0,0,0,5,0,0,0,0]],
                "edge_vertices":[[1,1],[0,0]], "face_wires":[[[[1,true]],[[0,false]]],null]
            }),
        };
        let loops = part.face_chains(0).unwrap();
        assert_eq!(loops[0].edges, ["edge-1"]);
        assert!(!loops[0].reversed);
        assert_eq!(loops[1].edges, ["edge-0"]);
        assert!(loops[1].reversed);
        assert!(part.face_chains(1).is_err());
        assert!(part.face_chains(2).is_err());
    }

    #[test]
    fn imported_cube_edges_bound_each_face_and_normals_have_right_angles() {
        let part = crate::analyse_step(include_bytes!(
            "../../../../cam/fixtures/step-units/cube-mm.step"
        ))
        .unwrap();
        let owners = part.edge_faces().unwrap();
        for (face, adjacency) in part.mesh["face_adjacency"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let picked = owners
                .iter()
                .enumerate()
                .filter(|(_, fs)| fs.contains(&face))
                .map(|(i, _)| format!("edge-{i}"))
                .collect::<Vec<_>>();
            let chains = part.face_chains(face).unwrap();
            assert_eq!(chains.len(), 1);
            assert_eq!(part.resolve_chain(&chains[0]).unwrap().len(), 5);
            assert_eq!(picked.len(), 4);
            assert_eq!(part.edge_loop(&picked).unwrap().len(), 5);
            let neighbors = adjacency.as_array().unwrap();
            assert_eq!(neighbors.len(), 4);
            assert!(
                neighbors
                    .iter()
                    .all(|n| (n["angleDeg"].as_f64().unwrap() - 90.).abs() < 1e-8)
            );
        }
    }

    #[test]
    fn imported_bracket_face_has_a_separate_outer_wire_and_hole() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let face_count = part.mesh["faces"].as_array().unwrap().len();
        let wires = (0..face_count)
            .filter_map(|face| part.face_chains(face).ok())
            .find(|wires| wires.len() > 1)
            .expect("a bracket face with an editable hole");
        for wire in &wires {
            let points = part.resolve_chain(wire).unwrap();
            assert!(wire.closed);
            assert_eq!(points.first(), points.last());
        }
        for hole in &wires[1..] {
            assert!(hole.edges.iter().all(|edge| !wires[0].edges.contains(edge)));
        }
    }

    #[test]
    fn imported_full_cylindrical_face_preserves_both_rim_chains() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/bracket.step")).unwrap();
        let cylinders = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "cylinder");
        let has_two_rims = cylinders
            .filter_map(|f| part.face_chains(f["id"].as_u64()? as usize).ok())
            .any(|wires| {
                wires.len() == 2
                    && wires.iter().all(|wire| {
                        let points = part.resolve_chain(wire).unwrap();
                        points.len() >= 8 && points.first() == points.last()
                    })
            });
        assert!(has_two_rims, "one complete bore wall has two true 3D rims");
    }

    #[test]
    fn mold_has_tangent_neighbors_with_reciprocal_angles() {
        let part =
            crate::analyse_step(include_bytes!("../../../../cam/samples/mold.step")).unwrap();
        let adjacency = part.mesh["face_adjacency"].as_array().unwrap();
        let mut tangent = false;
        for (face, neighbors) in adjacency.iter().enumerate() {
            for neighbor in neighbors.as_array().unwrap() {
                let other = neighbor["face"]
                    .as_str()
                    .unwrap()
                    .strip_prefix("face-")
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                assert!(
                    adjacency[other]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|n| n["face"] == format!("face-{face}")
                            && n["angleDeg"] == neighbor["angleDeg"])
                );
                tangent |= neighbor["angleDeg"].as_f64().unwrap() < 0.1;
            }
        }
        assert!(tangent);
    }
}
