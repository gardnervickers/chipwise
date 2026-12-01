// JSON has no numeric infinities. Preserve unbounded margins across formats.
use serde::{Deserialize, Deserializer, Serializer, de};

pub(super) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    match *value {
        f64::INFINITY => serializer.serialize_str("infinity"),
        f64::NEG_INFINITY => serializer.serialize_str("-infinity"),
        number => serializer.serialize_f64(number),
    }
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Float {
        Number(f64),
        Extent(String),
    }
    match Float::deserialize(deserializer)? {
        Float::Number(value) if !value.is_nan() => Ok(value),
        Float::Extent(extent) if extent == "infinity" => Ok(f64::INFINITY),
        Float::Extent(extent) if extent == "-infinity" => Ok(f64::NEG_INFINITY),
        _ => Err(de::Error::custom("expected a margin or a signed infinity")),
    }
}

pub(super) mod optional {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Deserialize, Serialize)]
    struct Margin(#[serde(with = "super")] f64);

    pub(crate) fn serialize<S: Serializer>(
        value: &Option<f64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.map(Margin).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<f64>, D::Error> {
        Option::<Margin>::deserialize(deserializer).map(|value| value.map(|margin| margin.0))
    }
}
