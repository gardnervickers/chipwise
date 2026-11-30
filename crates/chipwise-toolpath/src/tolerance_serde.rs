// TODO(WP-01): delete these adapters when chipwise-geom owns named stage keys.
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage, ToleranceUse};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stages<T> {
    tessellation: T,
    contact: T,
    orientation: T,
    fitting: T,
    post: T,
}

impl<T> Stages<T> {
    fn from_array([tessellation, contact, orientation, fitting, post]: [T; 5]) -> Self {
        Self {
            tessellation,
            contact,
            orientation,
            fitting,
            post,
        }
    }

    fn into_array(self) -> [T; 5] {
        [
            self.tessellation,
            self.contact,
            self.orientation,
            self.fitting,
            self.post,
        ]
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    total: f64,
    shares: Stages<f64>,
}

#[derive(Serialize)]
struct Use {
    used: Stages<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialUse {
    used: PartialStages,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PartialStages {
    tessellation: f64,
    contact: f64,
    orientation: f64,
    fitting: f64,
    post: f64,
}

pub(crate) mod budget_serde {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        budget: &ToleranceBudget,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Budget {
            total: budget.total(),
            shares: Stages::from_array(ToleranceStage::ALL.map(|stage| budget.share(stage))),
        }
        .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<ToleranceBudget, D::Error> {
        let Budget { total, shares } = Budget::deserialize(deserializer)?;
        ToleranceBudget::new(total, shares.into_array()).map_err(de::Error::custom)
    }
}

pub(crate) mod usage_serde {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        usage: &ToleranceUse,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Use {
            used: Stages::from_array(ToleranceStage::ALL.map(|stage| usage.used(stage))),
        }
        .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<ToleranceUse, D::Error> {
        let PartialStages {
            tessellation,
            contact,
            orientation,
            fitting,
            post,
        } = PartialUse::deserialize(deserializer)?.used;
        let deviations = [tessellation, contact, orientation, fitting, post];
        let mut usage = ToleranceUse::default();
        for (stage, deviation) in ToleranceStage::ALL.into_iter().zip(deviations) {
            usage.record(stage, deviation).map_err(de::Error::custom)?;
        }
        Ok(usage)
    }
}
