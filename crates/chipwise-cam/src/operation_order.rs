//! Schedule independently targeted finishing passes on the current cutter.
use crate::{Operation, job};
use serde_json::Value;
use std::{collections::HashMap, ops::Range};

struct Finish<'a> {
    span: Range<usize>,
    faces: &'a [Value],
}

fn finish(op: &Value, span: Range<usize>) -> Option<Finish<'_>> {
    // Facing determines reach. Roughing, rest passes, holes, edge breaks
    // and the outside profile retain their relationship to other cuts.
    if op["ball_rest"] == true
        || !matches!(
            op["kind"].as_str(),
            Some("flat_finish" | "parallel_finish" | "waterline_finish" | "scallop_finish")
        )
    {
        return None;
    }
    let faces = op["target_faces"]
        .as_array()
        .filter(|faces| !faces.is_empty())?;
    Some(Finish { span, faces })
}

pub(super) fn group_tools(
    setup: &Value,
    native: &mut Vec<Value>,
    parents: &HashMap<String, String>,
) {
    let tool = |index: usize| native.get(index).and_then(|op| op["tool"].as_str());
    let mut spans = HashMap::new();
    let mut start = 0;
    for group in native.chunk_by(|a, b| parent(a, parents) == parent(b, parents)) {
        let end = start + group.len();
        spans.insert(parent(&group[0], parents), start..end);
        start = end;
    }
    let operations = setup["operations"].as_array().expect("setup operations");
    let mut permutation: Vec<_> = (0..native.len()).collect();
    let mut passes = Vec::new();
    let mut grouped = false;
    // Disabled and unlowered operations have no motions or stock dependency.
    let lowered = operations.iter().filter_map(|op| {
        let span = spans.get(op["id"].as_str()?)?.clone();
        let stock_dependent = native[span.clone()]
            .iter()
            .any(|op| op["rest_threshold_mm"].is_number() || op["rest_tolerance_mm"].is_number());
        Some(if stock_dependent {
            None
        } else {
            finish(op, span)
        })
    });
    for candidate in lowered.chain([None]) {
        if let Some(candidate) = candidate {
            passes.push(candidate);
            continue;
        }
        if passes.len() > 1
            && passes
                .windows(2)
                .all(|pair| pair[0].span.end == pair[1].span.start)
        {
            let first = passes[0].span.start;
            let end = passes.last().unwrap().span.end;
            let entering = first.checked_sub(1).and_then(|i| tool(permutation[i]));
            let order = schedule(&passes, &tool, entering);
            let count = |indices: &[usize]| {
                let mut previous = entering;
                indices
                    .iter()
                    .copied()
                    .filter_map(&tool)
                    .chain(tool(end))
                    .filter(|&current| {
                        let changed = previous != Some(current);
                        previous = Some(current);
                        changed
                    })
                    .count()
            };
            if count(&order) < count(&permutation[first..end]) {
                permutation[first..end].copy_from_slice(&order);
                grouped = true;
            }
        }
        passes.clear();
    }
    if grouped {
        let mut input: Vec<_> = std::mem::take(native).into_iter().map(Some).collect();
        *native = permutation
            .into_iter()
            .map(|index| input[index].take().expect("each native operation once"))
            .collect();
    }
}

fn parent<'a>(operation: &'a Value, parents: &'a HashMap<String, String>) -> &'a str {
    let id = operation["id"].as_str().expect("lowered operation ID");
    parents.get(id).map_or(id, String::as_str)
}

fn schedule<'a>(
    passes: &[Finish<'_>],
    tool: impl Fn(usize) -> Option<&'a str>,
    mut current: Option<&'a str>,
) -> Vec<usize> {
    let mut scheduled = vec![false; passes.len()];
    let mut order = Vec::new();
    for _ in passes {
        let next = passes
            .iter()
            .enumerate()
            .filter(|(index, pass)| {
                !scheduled[*index]
                    && passes[..*index].iter().enumerate().all(|(prior, other)| {
                        scheduled[prior]
                            || pass.faces.iter().all(|face| !other.faces.contains(face))
                    })
            })
            .min_by_key(|(_, pass)| tool(pass.span.start) != current)
            .map(|(index, _)| index)
            .expect("the first unfinished pass is always eligible");
        scheduled[next] = true;
        let pass = &passes[next];
        current = tool(pass.span.end - 1);
        order.extend(pass.span.clone());
    }
    order
}

pub(super) fn publish_order(operations: &mut [Operation], native: &[job::Job]) {
    for operation in operations.iter_mut() {
        operation.planned_order = None;
    }
    for setup in native {
        let mut order = Vec::new();
        for op in setup.manifest["operations"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let id = setup.operation_id(op["id"].as_str().expect("lowered operation ID"));
            if order.last().is_none_or(|prior| *prior != id) {
                order.push(id);
            }
        }
        let mut local = operations
            .iter_mut()
            .filter(|op| op.setup == setup.setup)
            .collect::<Vec<_>>();
        let ranks: HashMap<_, _> = order
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let slots: Vec<_> = local
            .iter()
            .enumerate()
            .filter_map(|(index, op)| ranks.get(op.id.as_str()).map(|rank| (index, *rank)))
            .collect();
        if slots.windows(2).all(|pair| pair[0].1 < pair[1].1) {
            continue;
        }
        let mut sequence: Vec<_> = slots.iter().map(|(index, _)| *index).collect();
        sequence.sort_by_key(|index| ranks[local[*index].id.as_str()]);
        for (index, op) in local.iter_mut().enumerate() {
            op.planned_order = Some(index as u32);
        }
        for ((slot, _), index) in slots.into_iter().zip(sequence) {
            local[index].planned_order = Some(slot as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn groups_independent_authored_finishes_across_disabled_passes() {
        let setup = json!({"operations":[
            {"id":"rough","kind":"roughing"},
            {"id":"finish-a","kind":"parallel_finish","target_faces":[1]},
            {"id":"disabled","kind":"holes","enabled":false},
            {"id":"finish-b","kind":"scallop_finish","target_faces":[2],"user_authored":true},
            {"id":"finish-c","kind":"parallel_finish","target_faces":[1],"user_authored":true},
            {"id":"outside","kind":"outside_profile"}
        ]});
        let native = vec![
            json!({"id":"rough","tool":"T7"}),
            json!({"id":"finish-a","tool":"T10"}),
            json!({"id":"finish-b","tool":"T7"}),
            json!({"id":"finish-c","tool":"T10"}),
            json!({"id":"outside","tool":"T7"}),
        ];
        let mut grouped = native.clone();
        group_tools(&setup, &mut grouped, &HashMap::new());
        assert_eq!(
            grouped
                .iter()
                .map(|op| op["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["rough", "finish-b", "finish-a", "finish-c", "outside"]
        );

        let mut shared = setup.clone();
        shared["operations"][3]["target_faces"] = json!([1]);
        let mut ordered = native.clone();
        group_tools(&shared, &mut ordered, &HashMap::new());
        assert_eq!(ordered, native);

        let mut rest = native.clone();
        rest[2]["rest_threshold_mm"] = json!(0.05);
        group_tools(&setup, &mut rest, &HashMap::new());
        assert_eq!(rest[2]["id"], "finish-b");
    }
}
