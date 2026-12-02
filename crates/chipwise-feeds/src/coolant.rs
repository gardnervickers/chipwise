//! Starting coolant adjustments for known material and cutter families.
use crate::explain::{Explanation, LimitKind};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoolantMode {
    #[default]
    Flood,
    Mist,
    Air,
    Off,
}

impl CoolantMode {
    fn label(self) -> &'static str {
        match self {
            Self::Flood => "Flood",
            Self::Mist => "Mist",
            Self::Air => "Air blast",
            Self::Off => "Coolant off",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoolantSeverity {
    #[default]
    None,
    Note,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoolantEffect {
    pub speed_scale: f64,
    pub chipload_scale: f64,
    pub recommended: CoolantMode,
    pub severity: CoolantSeverity,
    pub explanations: Vec<Explanation>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoolantNote {
    pub severity: CoolantSeverity,
    pub text: String,
}

#[derive(Deserialize)]
struct Family {
    names: Vec<String>,
    recommended: CoolantMode,
    tools: BTreeMap<String, BTreeMap<CoolantMode, [f64; 2]>>,
    notes: BTreeMap<CoolantMode, CoolantNote>,
}

#[derive(Deserialize)]
struct CoolantTable {
    default_scales: [f64; 2],
    tool_materials: BTreeMap<String, Vec<String>>,
    families: BTreeMap<String, Family>,
}

fn table() -> &'static CoolantTable {
    static DATA: OnceLock<CoolantTable> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("tables/coolant_effects.json"))
            .expect("bundled coolant table")
    })
}

fn profile_key(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .to_ascii_lowercase()
}

fn material_family(material: &str) -> Option<(&'static String, &'static Family)> {
    let key = profile_key(material);
    table()
        .families
        .iter()
        .find(|(id, family)| **id == key || family.names.contains(&key))
}

/// Whether the material belongs to the plastics machining family.
pub fn is_plastics(material: &str) -> bool {
    material_family(material).is_some_and(|(id, _)| id == "plastics")
}

/// Look up starting speed and chipload factors by material profile or family ID
/// and cutter material. Unclassified inputs keep neutral factors and carry a
/// note so a caller can disclose the absence of a matching row.
pub fn coolant_effect(material: &str, tool_material: &str, mode: CoolantMode) -> CoolantEffect {
    coolant_for_cut(material, tool_material, mode).0
}

pub(crate) fn coolant_for_cut(
    material: &str,
    tool_material: &str,
    mode: CoolantMode,
) -> (CoolantEffect, Vec<CoolantNote>) {
    let table = table();
    let tool_material_key = profile_key(tool_material);
    let family = material_family(material);
    let tool_key = table.tool_materials.iter().find_map(|(key, names)| {
        (key == &tool_material_key || names.contains(&tool_material_key)).then_some(key)
    });
    let row = family.and_then(|(_, family)| tool_key.and_then(|key| family.tools.get(key)));
    let scales = row.and_then(|row| row.get(&mode).copied());
    let [speed_scale, chipload_scale] = scales.unwrap_or(table.default_scales);
    let recommended = family.map_or(mode, |(_, family)| family.recommended);
    let mut notes = Vec::new();
    if let Some(note) = family.and_then(|(_, family)| family.notes.get(&mode)) {
        notes.push(note.clone());
    }
    if row.is_none() {
        notes.push(CoolantNote {
            severity: CoolantSeverity::Note,
            text: format!(
                "The coolant table has no row for {material} and {tool_material}. Baseline factors apply."
            ),
        });
    }
    let severity = if notes
        .iter()
        .any(|note| note.severity == CoolantSeverity::Warning)
    {
        CoolantSeverity::Warning
    } else if notes
        .iter()
        .any(|note| note.severity == CoolantSeverity::Note)
    {
        CoolantSeverity::Note
    } else {
        CoolantSeverity::None
    };
    let source = match (family, tool_key, scales) {
        (Some((family, _)), Some(tool), Some(_)) => {
            format!("coolant_effects.{family}.{tool}")
        }
        _ => "coolant_effects.default_scales".into(),
    };
    let notes_text = notes
        .iter()
        .map(|note| note.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let explanations = [
        ("speed_scale", "surface speed", speed_scale),
        ("chipload_scale", "chipload", chipload_scale),
    ]
    .into_iter()
    .map(|(field, label, value)| {
        let mut text = format!(
            "{} uses {:.0}% of the baseline {label} for {material} with {tool_material}. {} is the starting coolant recommendation.",
            mode.label(),
            value * 100.0,
            recommended.label(),
        );
        if !notes_text.is_empty() {
            text.push(' ');
            text.push_str(&notes_text);
        }
        Explanation {
            field: field.into(),
            value,
            unit: "fraction".into(),
            limited_by: LimitKind::Coolant,
            text,
            source: source.clone(),
        }
    })
    .collect();
    (
        CoolantEffect {
            speed_scale,
            chipload_scale,
            recommended,
            severity,
            explanations,
        },
        notes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_have_material_and_cutter_specific_effects() {
        let ti = coolant_effect("Ti-6Al-4V", "carbide", CoolantMode::Off);
        assert_eq!(ti.speed_scale, 0.5);
        assert_eq!(ti.chipload_scale, 0.8);
        assert_eq!(ti.recommended, CoolantMode::Flood);
        assert_eq!(ti.severity, CoolantSeverity::Warning);
        assert!(ti.explanations[0].text.contains("Heat concentrates"));
        let al = coolant_effect("aluminum", "carbide", CoolantMode::Off);
        assert!(al.explanations[0].text.contains("weld"));
        assert_eq!(al.recommended, CoolantMode::Flood);
        assert!(coolant_effect("aluminum", "HSS", CoolantMode::Off).speed_scale < al.speed_scale);
        let acetal = coolant_effect("acetal", "HSS", CoolantMode::Flood);
        assert_eq!(acetal.recommended, CoolantMode::Air);
        assert_eq!(acetal.speed_scale, 1.0);
        let cast_iron = coolant_effect("cast_iron", "carbide", CoolantMode::Off);
        assert_eq!(cast_iron.recommended, CoolantMode::Off);
        assert_eq!(cast_iron.speed_scale, 1.0);
    }

    #[test]
    fn all_flood_factors_are_neutral() {
        for material in table().families.keys() {
            for tool in table().tool_materials.keys() {
                let flood = coolant_effect(material, tool, CoolantMode::Flood);
                assert_eq!((flood.speed_scale, flood.chipload_scale), (1.0, 1.0));
            }
        }
    }

    #[test]
    fn coolant_dispatch_round_trips() {
        let result = crate::dispatch_result(
            "coolant_effect",
            &serde_json::json!({"material":"titanium","tool_material":"hss","mode":"off"}),
        )
        .unwrap();
        let effect: CoolantEffect = serde_json::from_value(result).unwrap();
        assert_eq!(effect, coolant_effect("titanium", "hss", CoolantMode::Off));
    }
}
