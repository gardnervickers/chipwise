//! Named JSON cutter descriptions for the command-line utility and custom hosts.
//! Register factories on a host-owned registry and pass it to [`JsonSession`].
use crate::geometry::{AxialBand, AxialBands, CutterGeometry, GeometryCatalog};
use crate::{Shape, Tool};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, hash_map::Entry};

mod force;
mod session;
pub use session::JsonSession;

/// A factory translates one whole descriptor, including its `shape` tag. It can
/// return a primitive [`Tool`] or call [`GeometryCatalog::register`] for a provider.
type Factory = dyn Fn(&Value, &mut GeometryCatalog) -> Result<Tool, String> + Send + Sync;

pub struct CutterDescriptors {
    factories: HashMap<String, Box<Factory>>,
}

impl Default for CutterDescriptors {
    fn default() -> Self {
        let mut this = Self {
            factories: HashMap::new(),
        };
        for name in ["flat", "ball", "bull", "cone", "unsupported"] {
            this.factories.insert(name.into(), Box::new(primitive));
        }
        this.factories.insert("bands".into(), Box::new(bands));
        this
    }
}

impl CutterDescriptors {
    pub fn register(
        &mut self,
        name: &str,
        factory: impl Fn(&Value, &mut GeometryCatalog) -> Result<Tool, String> + Send + Sync + 'static,
    ) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("A cutter shape requires a name".into());
        }
        match self.factories.entry(name.to_owned()) {
            Entry::Occupied(_) => Err(format!("Cutter shape {name:?} is already registered")),
            Entry::Vacant(entry) => {
                entry.insert(Box::new(factory));
                Ok(())
            }
        }
    }

    /// Resolve against the same geometry catalog that will be used to build the model.
    pub fn resolve(
        &self,
        descriptor: &Value,
        catalog: &mut GeometryCatalog,
    ) -> Result<Tool, String> {
        let name = descriptor
            .get("shape")
            .and_then(Value::as_str)
            .ok_or("Expected a cutter descriptor with a string shape")?;
        let factory = self
            .factories
            .get(name)
            .ok_or_else(|| format!("Unknown cutter shape {name:?}"))?;
        factory(descriptor, catalog)
    }
}

#[derive(Deserialize)]
#[serde(tag = "shape", rename_all = "lowercase")]
enum Nose {
    Flat,
    Ball,
    Bull {
        #[serde(rename = "cornerRadius")]
        corner_radius: f64,
    },
    Cone {
        slope: f64,
        #[serde(rename = "tipRadius", default)]
        tip_radius: f64,
    },
    Unsupported,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Primitive {
    radius: f64,
    flute_length: f64,
    #[serde(flatten)]
    nose: Nose,
}

fn primitive(value: &Value, _: &mut GeometryCatalog) -> Result<Tool, String> {
    let input: Primitive = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    let shape = match input.nose {
        Nose::Flat => Shape::Flat,
        Nose::Ball => Shape::Ball,
        Nose::Bull { corner_radius } => Shape::Bull { corner_radius },
        Nose::Cone { slope, tip_radius } => Shape::Cone { slope, tip_radius },
        Nose::Unsupported => Shape::Unsupported,
    };
    Ok(Tool {
        radius: input.radius,
        flute_length: input.flute_length,
        shape,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Band {
    bottom: f64,
    top: f64,
    radius: f64,
}

fn bands(value: &Value, catalog: &mut GeometryCatalog) -> Result<Tool, String> {
    let input = value
        .get("bands")
        .ok_or("A bands cutter requires a bands array")?;
    let items: Vec<Band> = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
    let bands = items
        .into_iter()
        .map(|b| AxialBand {
            bottom: b.bottom,
            top: b.top,
            radius: b.radius,
        })
        .collect();
    let geometry = AxialBands::new(bands)?;
    let (radius, height) = geometry.dimensions();
    for (name, derived) in [("radius", radius), ("fluteLength", height)] {
        if let Some(explicit) = value.get(name) {
            if explicit.as_f64() != Some(derived) {
                return Err(format!(
                    "{name} must match the bands' extent ({derived} mm)"
                ));
            }
        }
    }
    catalog.register(geometry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn registered_factory_runs_once_for_repeated_json_moves_and_rejects_replacement() {
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = Arc::clone(&calls);
        let mut descriptors = CutterDescriptors::default();
        descriptors
            .register("wheel", move |input, catalog| {
                observed.fetch_add(1, Ordering::Relaxed);
                let thickness = input["thickness"]
                    .as_f64()
                    .ok_or("wheel requires thickness")?;
                catalog.register(AxialBands::new(vec![AxialBand {
                    bottom: 0.0,
                    top: thickness,
                    radius: 2.0,
                }])?)
            })
            .unwrap();
        assert!(descriptors.register("wheel", primitive).is_err());
        let mut session = JsonSession::new(descriptors);
        let chord = json!({"from":[-5,0,-2],"to":[5,0,-2],"dir":1,"kind":"cut",
            "tool":{"shape":"wheel","thickness":1}});
        let request = json!({"stock":{"min":{"x":-10,"y":-10,"z":-5},"max":{"x":10,"y":10,"z":0}},
            "moves":[chord, chord], "samples":[{"index":0,"fraction":0.5},{"index":1,"fraction":0.5}]});
        let reply = session.handle(&request.to_string()).unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(reply["results"][0]["angleDeg"], 180.0);
        assert_eq!(reply["results"][1]["angleDeg"], 0.0);
        // Invalid re-registration keeps the original program available for live queries.
        let mut invalid = request;
        invalid["moves"][0]["tool"]["shape"] = json!("missing");
        assert!(session.handle(&invalid.to_string()).is_err());
        assert_eq!(
            session
                .handle(r#"{"samples":[{"index":0,"fraction":0.5}]}"#)
                .unwrap()["results"][0]["angleDeg"],
            180.0
        );
    }

    #[test]
    fn declared_band_envelope_must_agree_with_the_geometry() {
        let registry = CutterDescriptors::default();
        for (field, invalid) in [
            ("radius", json!(5)),
            ("fluteLength", json!(3)),
            ("radius", Value::Null),
        ] {
            let mut descriptor = json!({"shape":"bands","bands":[{"bottom":0,"top":2,"radius":4}]});
            descriptor[field] = invalid;
            assert!(
                registry
                    .resolve(&descriptor, &mut GeometryCatalog::default())
                    .unwrap_err()
                    .contains(field)
            );
        }
    }
}
