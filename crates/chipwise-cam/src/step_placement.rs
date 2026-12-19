//! CAM uses the document coordinates of a product's first occurrence.
//! Specify numbers its topology in the product definition instead. Place the
//! native shape once, before deriving any geometric data from those slots.

use haecceity::step::IDENTITY;
use specify_core::part::{File, LoadedPart};
use step_io::model::{
    CartesianPointRef, ContextDependentShapeRepresentation, DirectionRef,
    ItemDefinedTransformation, NextAssemblyUsageOccurrence, RepresentationItemRef,
};

use step_io::parser::{Attribute, RawEntity};

fn attributes<'a>(entity: &'a RawEntity, kind: &str) -> Option<&'a [Attribute]> {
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

/// Load the selected product in document coordinates. As in Specify, no
/// product index means the file must have just one distinct product.
/// Other occurrences remain separately addressable by their placement index.
pub(crate) fn load_placed_product(
    file: &File,
    product: Option<usize>,
) -> Result<LoadedPart, String> {
    let import_error = |e: String| format!("STEP import failed: {e}");
    let mut loaded = file
        .load(product)
        .map_err(|e| import_error(e.to_string()))?;
    check_occurrences(&loaded.bytes).map_err(import_error)?;
    let placement = loaded.placements.first().ok_or_else(|| {
        import_error(format!(
            "Missing STEP placement for product {}",
            loaded.binding.part
        ))
    })?;
    // Full precision, with nested transforms composed and translations
    // already converted to mm. File::parts() rounds for display.
    if *placement != IDENTITY {
        loaded.part = loaded
            .part
            .transformed(placement)
            .map_err(|e| import_error(e.to_string()))?;
    }
    Ok(loaded)
}

// The scene API pads short coordinates and directions with zero. This can
// produce a perfectly rigid but invented transform from a 2D origin.
fn check_dimensions(model: &step_io::StepModel) -> Result<(), String> {
    for (_, transform) in model.all::<ItemDefinedTransformation>() {
        for item in [&transform.transform_item_1, &transform.transform_item_2] {
            let RepresentationItemRef::Axis2Placement3d(id) = item else {
                continue; // An occurrence referencing this fails transform() below.
            };
            let frame = &model[*id];
            let origin_3d = matches!(&frame.location, CartesianPointRef::CartesianPoint(point)
                if model[*point].coordinates.len() == 3);
            let axes_3d = [&frame.axis, &frame.ref_direction]
                .into_iter()
                .flatten()
                .all(|axis| {
                    matches!(axis, DirectionRef::Direction(direction)
                    if model[*direction].direction_ratios.len() == 3)
                });
            if !origin_3d || !axes_3d {
                return Err("Incomplete 3D STEP placement".into());
            }
        }
    }
    Ok(())
}

// The geometry reader substitutes identity when an occurrence's frames
// cannot be resolved. Validate before accepting its composed placements.
// An ordinary root solid needs no assembly relationship.
fn check_occurrences(bytes: &[u8]) -> Result<(), String> {
    if !bytes
        .split(|b| !b.is_ascii_alphanumeric() && *b != b'_')
        .any(|word| {
            word.eq_ignore_ascii_case(b"NEXT_ASSEMBLY_USAGE_OCCURRENCE")
                || word.eq_ignore_ascii_case(b"CONTEXT_DEPENDENT_SHAPE_REPRESENTATION")
        })
    {
        return Ok(());
    }
    let (model, report) = step_io::read(bytes).map_err(|e| e.to_string())?;
    if !report.dropped.is_empty() {
        let graph = step_io::parser::parse(bytes).map_err(|e| e.to_string())?;
        for (id, _) in report.dropped {
            if graph.entities.get(&id).is_some_and(|entity| {
                attributes(entity, "NEXT_ASSEMBLY_USAGE_OCCURRENCE").is_some()
                    || attributes(entity, "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION").is_some()
            }) {
                return Err(format!("Unresolved STEP placement #{id}"));
            }
        }
    }
    check_dimensions(&model)?;
    let scene = model.scene();
    let mut count = 0;
    for definition in scene.all_product_definitions() {
        for occurrence in definition.occurrences() {
            count += 1;
            if occurrence.definition().is_none()
                || !occurrence
                    .transform()
                    .and_then(|t| t.matrix())
                    .is_some_and(|m| m.into_iter().flatten().all(f64::is_finite))
            {
                return Err("Missing or invalid STEP component placement".into());
            }
        }
    }
    // Each resolved usage needs its own relationship. Transform() takes
    // the first match, so extra relationships would be silently ignored.
    if count != model.all::<NextAssemblyUsageOccurrence>().count()
        || count != model.all::<ContextDependentShapeRepresentation>().count()
    {
        return Err("Missing or ambiguous STEP component placement".into());
    }
    if let Some(warning) = scene.warnings().first() {
        return Err(format!("Ambiguous STEP component placement: {warning}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_incomplete_translation_is_not_padded_with_zero() {
        let step = include_str!("../../../cam/fixtures/coupons/one-part-assembly.step").replace(
            "#16 = CARTESIAN_POINT('',(0.,0.,0.))",
            "#16 = CARTESIAN_POINT('',(3.,4.))",
        );
        assert!(
            check_occurrences(step.as_bytes())
                .unwrap_err()
                .contains("placement")
        );
    }
}
