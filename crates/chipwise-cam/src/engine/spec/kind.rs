//! The native operation kinds. Each kind's spelling is written here once;
//! the strategy table, the kind constants and the wire format derive from it.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

macro_rules! op_kinds {
    ($($variant:ident = $name:literal),+ $(,)?) => {
        /// A native operation kind: one per strategy in the spec table.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum OpKind {
            $($variant),+
        }

        impl OpKind {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),+
                }
            }
        }
    };
}

op_kinds! {
    Facing = "facing",
    Roughing = "roughing",
    ParallelFinish = "parallel_finish",
    WaterlineFinish = "waterline_finish",
    SwarfFinish = "swarf_finish",
    SteepShallowFinish = "steep_shallow_finish",
    ScallopFinish = "scallop_finish",
    FlatFinish = "flat_finish",
    OutsideProfile = "outside_profile",
    Spot = "spot",
    Tap = "tap",
    Drilling = "drilling",
    Reaming = "reaming",
    Holes = "holes",
    Counterbore = "counterbore",
    Slot = "slot",
    Thread = "thread",
    WallFinish = "wall_finish",
    EdgeChamfer = "edge_chamfer",
    Rest = "rest",
    RestRough = "rest_rough",
    Pencil = "pencil",
    Trace = "trace",
    WrappedPocket = "wrapped_pocket",
    WrappedTrace = "wrapped_trace",
    RotaryRough = "rotary_rough",
    RotaryFinish = "rotary_finish",
    Bore = "bore",
}

impl OpKind {
    /// The kind spelled `name`, for the spec table: an unknown name fails
    /// the build there.
    pub(crate) const fn named(name: &str) -> Self {
        let mut index = 0;
        while index < Self::ALL.len() {
            if str_eq(Self::ALL[index].as_str(), name) {
                return Self::ALL[index];
            }
            index += 1;
        }
        panic!("unknown operation kind")
    }
}

const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut index = 0;
    while index < a.len() {
        if a[index] != b[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// A kind name that names no strategy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownOpKind(pub String);

impl fmt::Display for UnknownOpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown operation kind {:?}; expected one of ", self.0)?;
        for (index, kind) in OpKind::ALL.iter().enumerate() {
            if index > 0 {
                f.write_str(", ")?;
            }
            f.write_str(kind.as_str())?;
        }
        Ok(())
    }
}

impl std::error::Error for UnknownOpKind {}

impl FromStr for OpKind {
    type Err = UnknownOpKind;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str() == name)
            .ok_or_else(|| UnknownOpKind(name.to_owned()))
    }
}

impl fmt::Display for OpKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// Lets helpers that still take a kind's spelling accept an operation's
// kind while they move to OpKind (#242).
impl std::ops::Deref for OpKind {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for OpKind {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<OpKind> for String {
    fn from(kind: OpKind) -> Self {
        kind.as_str().to_owned()
    }
}

impl Serialize for OpKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for OpKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <std::borrow::Cow<'de, str>>::deserialize(deserializer)?;
        name.parse().map_err(de::Error::custom)
    }
}

// Comparisons with spelled kinds, while operations still carry their kind
// as a string.
impl PartialEq<str> for OpKind {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for OpKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for OpKind {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<OpKind> for str {
    fn eq(&self, other: &OpKind) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<OpKind> for &str {
    fn eq(&self, other: &OpKind) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<OpKind> for String {
    fn eq(&self, other: &OpKind) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<OpKind> for serde_json::Value {
    fn eq(&self, other: &OpKind) -> bool {
        self.as_str() == Some(other.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_their_spelling_and_serde() {
        for &kind in OpKind::ALL {
            assert_eq!(kind.as_str().parse::<OpKind>(), Ok(kind));
            assert_eq!(OpKind::named(kind.as_str()), kind);
            let json = serde_json::to_value(kind).unwrap();
            assert_eq!(json, kind.as_str());
            assert_eq!(serde_json::from_value::<OpKind>(json).unwrap(), kind);
        }
    }

    #[test]
    fn an_unknown_kind_is_refused_with_the_valid_kinds() {
        let error = serde_json::from_value::<OpKind>("rough3d".into()).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("\"rough3d\""), "{message}");
        assert!(message.contains("facing, roughing,"), "{message}");
    }
}
