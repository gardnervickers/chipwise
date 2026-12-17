use std::collections::BTreeSet;

use step_io::parser::{Attribute, RawEntity};

use crate::{Confidence, Evidence, Point, Units};

pub(super) fn attributes<'a>(entity: &'a RawEntity, kind: &str) -> Option<&'a [Attribute]> {
    match entity {
        RawEntity::Simple {
            name, attributes, ..
        } if name == kind => Some(attributes),
        RawEntity::Complex { parts, .. } => parts
            .iter()
            .find(|p| p.name == kind)
            .map(|p| p.attributes.as_slice()),
        _ => None,
    }
}

fn uniform_contexts(bytes: &[u8]) -> bool {
    let Ok(graph) = step_io::parser::parse(bytes) else {
        return false;
    };
    let mut contexts = BTreeSet::new();
    for entity in graph.entities.values() {
        let Some([Attribute::List(units)]) = attributes(entity, "GLOBAL_UNIT_ASSIGNED_CONTEXT")
        else {
            continue;
        };
        let assigned_lengths: BTreeSet<_> = units
            .iter()
            .filter_map(|unit| {
                let Attribute::EntityRef(id) = unit else {
                    return None;
                };
                attributes(graph.entities.get(id)?, "LENGTH_UNIT").map(|_| *id)
            })
            .collect();
        if assigned_lengths.len() > 1 {
            return false;
        }
        contexts.insert(assigned_lengths);
    }
    // Exporters can give each component a distinct but equivalent unit
    // entity. The same kernel as the importer qualifies every 3D context
    // and refuses disagreement on the physical conversion factor.
    contexts.len() <= 1 || haecceity::step::read_part_definitions_with_units(bytes).is_ok()
}

pub(crate) fn inspect(bytes: &[u8], center: Point, size: Point) -> (Units, bool) {
    let uniform = uniform_contexts(bytes);
    let unit = step_io::read(bytes)
        .ok()
        .and_then(|(model, _)| model.scene().units().length);
    let factor = unit
        .as_ref()
        .map(|unit| unit.to_si * 1000.0)
        .filter(|f| f.is_finite() && *f > 0.0);
    let inch_extent_count = size
        .into_iter()
        .filter(|&value| {
            let quarter_inches = value / 6.35;
            value >= 12.7 && (quarter_inches - quarter_inches.round()).abs() * 6.35 <= 0.025
        })
        .count();
    let is_mm = factor.is_some_and(|v| (v - 1.0).abs() < 1e-9);
    let units = Units {
        declared: unit.map(|u| u.name),
        mm_per_step_unit: uniform.then_some(factor).flatten(),
        converted_to_mm: uniform && factor.is_some() && !is_mm,
        looks_like_inches: uniform
            && (factor.is_some_and(|v| (v - 25.4).abs() < 1e-8)
                || (is_mm && inch_extent_count >= 2)),
        evidence: Evidence::new(
            center,
            vec![],
            if uniform && factor.is_some() {
                Confidence::High
            } else {
                Confidence::Low
            },
            "STEP length-unit declaration. The inch heuristic checks for a declared inch or at least two spans near quarter-inch multiples.",
        ),
    };
    (units, uniform)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = include_str!("../../../cam/samples/bracket.step");

    #[test]
    fn reads_metric_and_inch_factors() {
        let (metric, uniform) = inspect(FILE.as_bytes(), [0.0; 3], [120.0, 80.0, 25.0]);
        assert!(uniform);
        assert_eq!(metric.mm_per_step_unit, Some(1.0));
        let inch = FILE.replace(
            "#3086 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );",
            "#3086 = ( CONVERSION_BASED_UNIT('INCH',#9002) LENGTH_UNIT() NAMED_UNIT(#9001) );\n\
             #9000 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
             #9001 = DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.);\n\
             #9002 = LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#9000);",
        );
        assert_ne!(inch, FILE);
        let (inch, uniform) = inspect(inch.as_bytes(), [0.0; 3], [120.0, 80.0, 25.0]);
        assert!(uniform);
        assert!((inch.mm_per_step_unit.unwrap() - 25.4).abs() < 1e-9);
        assert!(inch.looks_like_inches && inch.converted_to_mm);
    }

    #[test]
    fn independent_assembly_contexts_can_agree_on_scale() {
        let assembly = include_str!("../../../cam/fixtures/coupons/one-part-assembly.step")
            .replace(".MILLI.,.METRE.", ".CENTI.,.METRE.");
        let (units, uniform) = inspect(assembly.as_bytes(), [0.; 3], [400., 300., 100.]);
        assert!(uniform);
        assert_eq!(units.mm_per_step_unit, Some(10.));
    }

    #[test]
    fn flags_distinct_length_contexts() {
        let source = FILE.replacen(
            "ENDSEC;\nEND-ISO",
            "#9010 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) );\n\
             #9011 = GLOBAL_UNIT_ASSIGNED_CONTEXT((#9010));\nENDSEC;\nEND-ISO",
            1,
        );
        assert_ne!(source, FILE);
        let (units, uniform) = inspect(source.as_bytes(), [0.0; 3], [120.0, 80.0, 25.0]);
        assert!(!uniform);
        assert_eq!(units.mm_per_step_unit, None);
    }
}
