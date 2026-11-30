// SPDX-License-Identifier: MIT
// Geometry fixtures adapted from camlib tests/planar.rs,
// src/planar/difference/tests.rs and fixtures/planar/residual-offset-layers.json
// at commit d05c0df. Copyright (c) 2026 camlib contributors.

use chipwise_geom::{
    Point2,
    plane2d::{Approximation, BooleanOp, Contour2, OffsetOptions, Region2, Seg2},
};
use serde::Deserialize;
use std::{collections::BTreeMap, f64::consts::PI};

#[derive(Deserialize)]
struct Fixture {
    construction_tolerance_mm: f64,
    inputs: BTreeMap<String, Vec<BulgeComponent>>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct BulgeComponent {
    outer: BulgeLoop,
    holes: Vec<BulgeLoop>,
}

#[derive(Deserialize)]
struct BulgeLoop {
    vertices: Vec<[f64; 3]>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    left: String,
    right: Option<String>,
    operation: Operation,
    delta_mm: Option<f64>,
    expected: Expected,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Offset,
    Union,
    Intersection,
    Difference,
    Xor,
}

#[derive(Deserialize)]
struct Expected {
    area_mm2: f64,
    perimeter_mm: f64,
    components: usize,
    holes: usize,
    arc_segments: usize,
    construction_error_mm: f64,
    probes: Vec<([f64; 2], Option<f64>)>,
}

impl Fixture {
    fn region(&self, name: &str) -> Region2 {
        let contours = self.inputs[name]
            .iter()
            .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes))
            .map(|loop_data| {
                Contour2::from_bulges(&loop_data.vertices, true, self.construction_tolerance_mm)
                    .unwrap_or_else(|e| panic!("{name} contour: {e}"))
            })
            .collect();
        Region2::from_contours(contours, self.construction_tolerance_mm)
            .unwrap_or_else(|e| panic!("{name} region: {e}"))
    }

    fn run(&self, case: &Case) -> (Region2, Approximation) {
        let lhs = self.region(&case.left);
        let options = OffsetOptions::default();
        match case.operation {
            Operation::Offset => {
                let output = lhs
                    .offset(case.delta_mm.unwrap(), options)
                    .unwrap_or_else(|e| panic!("{} offset: {e}", case.name));
                (output.region, output.approximation)
            }
            operation => {
                let rhs = self.region(case.right.as_deref().unwrap());
                let boolean = match operation {
                    Operation::Union => BooleanOp::Union,
                    Operation::Intersection => BooleanOp::Intersection,
                    Operation::Difference => BooleanOp::Difference,
                    Operation::Xor => BooleanOp::Xor,
                    Operation::Offset => unreachable!(),
                };
                let output = lhs
                    .boolean(&rhs, boolean, options)
                    .unwrap_or_else(|e| panic!("{} boolean: {e}", case.name));
                (output.region, output.approximation)
            }
        }
    }
}

impl Case {
    fn compare(&self, region: &Region2, approximation: Approximation) {
        let expected = &self.expected;
        let components = region.components();
        let holes: usize = components.iter().map(|c| c.holes.len()).sum();
        assert_eq!(components.len(), expected.components, "{}", self.name);
        assert_eq!(holes, expected.holes, "{}", self.name);
        let loops = components
            .iter()
            .flat_map(|c| std::iter::once(&c.outer).chain(&c.holes));
        if expected.arc_segments > 0 {
            assert!(
                loops
                    .clone()
                    .flat_map(|contour| contour.segments())
                    .any(|segment| matches!(segment, Seg2::Arc { .. })),
                "{} lost all reference arcs",
                self.name
            );
        }

        // The two pipelines can spend separate allowances on the same feature.
        // Camlib's reserve here excludes the source provenance: both kernels
        // compare the same realized input geometry.
        let distance_error = expected.construction_error_mm + approximation.total_error_mm() + 1e-8;
        let perimeter: f64 = loops.map(Contour2::length).sum();
        let area_error = 2. * expected.perimeter_mm.max(perimeter) * distance_error
            + (components.len() + holes) as f64 * PI * distance_error.powi(2)
            + 1e-8;
        let actual_area = region.area();
        assert!(
            (actual_area - expected.area_mm2).abs() <= area_error,
            "{} area {actual_area}, expected {} within {area_error}",
            self.name,
            expected.area_mm2,
        );
        for &(p, expect) in &expected.probes {
            let actual = region.signed_clearance(Point2::from_array(p));
            if let Some(expect) = expect {
                assert!(
                    (actual - expect).abs() <= distance_error,
                    "{} clearance at {p:?} is {actual}, expected {expect} within {distance_error}",
                    self.name
                );
            } else {
                assert_eq!(actual, f64::NEG_INFINITY, "{} empty at {p:?}", self.name);
            }
        }
    }
}

fn compare_cases(select: impl Fn(Operation) -> bool) {
    let fixtures: Fixture =
        serde_json::from_str(include_str!("fixtures/plane2d/camlib_d05c0df.json")).unwrap();
    for case in fixtures.cases.iter().filter(|case| select(case.operation)) {
        let first = fixtures.run(case);
        case.compare(&first.0, first.1);
        let second = fixtures.run(case);
        assert_eq!(
            serde_json::to_vec(&first).unwrap(),
            serde_json::to_vec(&second).unwrap(),
            "{} serialized nondeterministically",
            case.name
        );
    }
}

#[test]
fn differential_offsets_against_pinned_camlib() {
    compare_cases(|operation| matches!(operation, Operation::Offset));
}

#[test]
fn differential_booleans_against_pinned_camlib() {
    compare_cases(|operation| !matches!(operation, Operation::Offset));
}
