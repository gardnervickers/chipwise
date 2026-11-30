//! Content keys for caches of resolved operations and canonical toolpaths.

use std::fmt;

use chipwise_geom::TriMesh;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_yaml::Value;
use sha2::{Digest, Sha256};

use crate::select::{AvoidGeometry, Selection};

use super::{CollisionResponse, Linker, OpInput, PlanEnv, PlanOptions};

/// Camcore cache version. Bump the suffix when key encoding or planning
/// behavior changes incompatibly within the same package version.
pub const CAMCORE_FINGERPRINT_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "/1");

/// A 32-byte SHA-256 content key, serialized as lowercase hexadecimal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    /// Wrap a digest already computed by the caller.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The raw digest bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for Fingerprint {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Fingerprint {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        let error = || serde::de::Error::custom("expected a 64-digit hexadecimal fingerprint");
        let mut digest = [0; 32];
        if encoded.len() != digest.len() * 2 {
            return Err(error());
        }
        for (byte, pair) in digest.iter_mut().zip(encoded.as_bytes().as_chunks::<2>().0) {
            let pair = std::str::from_utf8(pair).map_err(|_| error())?;
            if !pair.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                return Err(error());
            }
            *byte = u8::from_str_radix(pair, 16).map_err(|_| error())?;
        }
        Ok(Self(digest))
    }
}

/// Caller-supplied content key for an immutable incoming stock snapshot.
/// Include the representation and all settings that affect its planning queries.
pub type StockFingerprint = Fingerprint;

/// A deterministic, framed hash stream. Begin custom components with a unique
/// identity and version, then write their output-affecting parameters in
/// schema order. Components with incomplete identity must mark the stream
/// uncacheable.
pub struct FingerprintHasher {
    digest: Sha256,
    cacheable: bool,
}

impl Default for FingerprintHasher {
    fn default() -> Self {
        Self {
            digest: Sha256::new(),
            cacheable: true,
        }
    }
}

impl FingerprintHasher {
    /// Opt out of caching the complete operation. Subsequent writes do not
    /// restore cacheability.
    pub fn mark_uncacheable(&mut self) {
        self.cacheable = false;
    }

    /// Append an integer in a fixed-width, architecture-independent format.
    pub fn write_u64(&mut self, value: u64) {
        self.raw([1]);
        self.raw(value.to_le_bytes());
    }

    /// Append a float's IEEE-754 bits, with either signed zero encoded as +0.
    pub fn write_f64(&mut self, value: f64) {
        self.raw([2]);
        self.raw(float_bits(value));
    }

    /// Append a length-prefixed string.
    pub fn write_str(&mut self, value: &str) {
        self.raw([3]);
        self.write_bytes(value.as_bytes());
    }

    /// Append length-prefixed bytes.
    pub fn write_bytes(&mut self, value: &[u8]) {
        self.raw([4]);
        self.raw((value.len() as u64).to_le_bytes());
        self.raw(value);
    }

    /// Append a value whose serialization preserves its full planning state.
    /// Maps are ordered by content and stored floats go through
    /// [Self::write_f64]. Write a stable schema identifier separately.
    /// Serialization errors mark the stream uncacheable.
    pub fn write_value<T: Serialize + ?Sized>(&mut self, value: &T) {
        self.raw([5]);
        match serde_yaml::to_value(value) {
            Ok(value) => self.value(&value),
            Err(_) => self.mark_uncacheable(),
        }
    }

    /// The content key, if all components provided cacheable inputs.
    pub fn finish(self) -> Option<Fingerprint> {
        self.cacheable
            .then(|| Fingerprint(self.digest.finalize().into()))
    }

    fn raw(&mut self, bytes: impl AsRef<[u8]>) {
        self.digest.update(bytes);
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::Null => self.raw([0]),
            Value::Bool(value) => self.raw([1, u8::from(*value)]),
            Value::Number(number) => {
                if number.is_nan() {
                    // YAML values discard NaN payload bits. The component
                    // can encode them explicitly with write_f64 instead.
                    self.mark_uncacheable();
                } else if let Some(value) = number.as_u64() {
                    self.raw([2]);
                    self.write_u64(value);
                } else if let Some(value) = number.as_i64() {
                    self.raw([3]);
                    self.raw(value.to_le_bytes());
                } else if let Some(value) = number.as_f64() {
                    self.raw([4]);
                    self.write_f64(value);
                } else {
                    self.mark_uncacheable();
                }
            }
            Value::String(value) => {
                self.raw([5]);
                self.write_str(value);
            }
            Value::Sequence(values) => {
                self.raw([6]);
                self.write_u64(values.len() as u64);
                for value in values {
                    self.value(value);
                }
            }
            Value::Mapping(mapping) => {
                self.raw([7]);
                self.write_u64(mapping.len() as u64);
                let mut entries = Vec::with_capacity(mapping.len());
                for (key, value) in mapping {
                    let mut entry = Self::default();
                    entry.value(key);
                    entry.value(value);
                    let Some(entry) = entry.finish() else {
                        self.mark_uncacheable();
                        return;
                    };
                    entries.push(entry);
                }
                entries.sort_unstable();
                for entry in entries {
                    self.raw(entry.as_bytes());
                }
            }
            Value::Tagged(value) => {
                self.raw([8]);
                self.write_str(&value.tag.to_string());
                self.value(&value.value);
            }
        }
    }

    fn mesh(&mut self, mesh: &TriMesh) {
        self.write_u64(mesh.vertices().len() as u64);
        for vertex in mesh.vertices() {
            let mut bytes = [0; 24];
            for (slot, coordinate) in bytes
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .zip(vertex.to_array())
            {
                *slot = float_bits(coordinate);
            }
            self.raw(bytes);
        }
        self.write_u64(mesh.triangles().len() as u64);
        for (&[a, b, c], face) in mesh.triangles().iter().zip(mesh.face_of()) {
            let mut bytes = [0; 16];
            for (slot, index) in bytes
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip([a, b, c, face.0])
            {
                *slot = index.to_le_bytes();
            }
            self.raw(bytes);
        }
        self.write_u64(mesh.faces().len() as u64);
        for face in mesh.faces() {
            self.write_value(face);
        }
    }
}

fn float_bits(value: f64) -> [u8; 8] {
    let bits = if value == 0.0 { 0 } else { value.to_bits() };
    bits.to_le_bytes()
}

/// Key a resolved operation using default planning options.
///
/// Supply the fingerprint of the exact stock snapshot in the environment.
/// Custom inputs may opt out by returning an uncacheable component. Use
/// [`plan_fingerprint`] for a canonical toolpath that includes linking.
pub fn op_fingerprint(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    incoming_stock: Option<StockFingerprint>,
) -> Option<Fingerprint> {
    op_fingerprint_with_options(job, env, incoming_stock, &PlanOptions::default())
}

/// Key a resolved operation using the supplied smoothing options.
pub fn op_fingerprint_with_options(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    incoming_stock: Option<StockFingerprint>,
    options: &PlanOptions,
) -> Option<Fingerprint> {
    operation_hasher(job, env, incoming_stock, options)?.finish()
}

/// Key a canonical toolpath using the operation, smoothing and linker inputs.
///
/// In addition to the environment's stock identity, supply the key for any
/// separately configured linker stock. A linker with no stock of its own
/// takes `None`. A custom linker must provide a stable component identity.
pub fn plan_fingerprint(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    incoming_stock: Option<StockFingerprint>,
    options: &PlanOptions,
    linker: &dyn Linker,
    linker_stock: Option<StockFingerprint>,
) -> Option<Fingerprint> {
    let mut h = operation_hasher(job, env, incoming_stock, options)?;
    h.write_str("chipwise/canonical-toolpath");
    linker.fingerprint(&mut h, linker_stock);
    h.finish()
}

fn operation_hasher(
    job: &OpInput<'_>,
    env: &PlanEnv<'_>,
    incoming_stock: Option<StockFingerprint>,
    options: &PlanOptions,
) -> Option<FingerprintHasher> {
    if env.pose_obstacles.is_some() || env.stock.is_some() != incoming_stock.is_some() {
        return None;
    }

    let mut h = FingerprintHasher::default();
    h.write_str("chipwise/camcore");
    h.write_str(CAMCORE_FINGERPRINT_VERSION);
    h.write_value(&job.op);
    h.write_value(&job.tool);
    h.write_value(&job.region);
    h.write_value(&job.projection);
    h.write_value(&job.fit_located_arcs);
    h.write_f64(job.allowance);
    h.write_f64(job.depth);
    h.write_f64(job.clearance_margin);
    h.write_value(&job.parameters);
    let feeds = job.feeds;
    for feed in [
        feeds.cut,
        feeds.lead,
        feeds.plunge,
        feeds.ramp,
        feeds.link,
        feeds.retract,
    ] {
        h.write_f64(feed);
    }
    h.write_value(&feeds.rapid);
    h.write_value(&options.smoothing.map(|smoothing| smoothing.max_turn_per_mm));
    collision_response(&mut h, job.collision_response);
    selection(&mut h, job.selection());
    h.write_value(&env.assembly);
    h.write_value(&env.tolerance);
    h.write_value(&incoming_stock);

    // Delimit each trait payload with its own digest. A component's schema
    // cannot change the frame boundaries of any following component.
    h.write_bytes(component_key(|key| job.chart.fingerprint(key))?.as_bytes());
    h.write_bytes(component_key(|key| job.pattern.fingerprint(key))?.as_bytes());
    h.write_bytes(component_key(|key| job.policy.fingerprint(key))?.as_bytes());
    h.write_bytes(component_key(|key| env.admissible.fingerprint(key))?.as_bytes());
    if !h.cacheable {
        return None;
    }

    h.write_u64(env.scene.obstacles().len() as u64);
    for obstacle in env.scene.obstacles() {
        h.write_str(obstacle.name);
        h.write_value(&obstacle.kind);
        h.write_f64(obstacle.required_clearance);
        h.write_f64(obstacle.allowance);
        h.mesh(obstacle.source.fingerprint_mesh()?);
    }
    h.mesh(env.part);
    Some(h)
}

fn component_key(write: impl FnOnce(&mut FingerprintHasher)) -> Option<Fingerprint> {
    let mut h = FingerprintHasher::default();
    write(&mut h);
    h.finish()
}

fn collision_response(h: &mut FingerprintHasher, response: CollisionResponse<'_>) {
    match response {
        CollisionResponse::TiltAway {
            max_tilt,
            directions,
        } => {
            h.write_str("tilt-away");
            h.write_f64(max_tilt);
            h.write_u64(directions as u64);
        }
        CollisionResponse::Lift { max } => {
            h.write_str("lift");
            h.write_f64(max);
        }
        CollisionResponse::Sequence(responses) => {
            h.write_str("sequence");
            h.write_u64(responses.len() as u64);
            for response in responses {
                if matches!(response, CollisionResponse::Sequence(_)) {
                    h.mark_uncacheable();
                    return;
                }
                collision_response(h, *response);
            }
        }
        CollisionResponse::Trim => h.write_str("trim"),
        CollisionResponse::Fail => h.write_str("fail"),
    }
}

fn selection(h: &mut FingerprintHasher, selection: &Selection) {
    h.write_value(&selection.target);
    h.write_value(&selection.containment);
    h.write_value(&selection.slope);
    h.write_value(&selection.height);
    h.write_u64(selection.avoid.len() as u64);
    for zone in &selection.avoid {
        h.write_str(&zone.name);
        h.write_f64(zone.clearance);
        if let AvoidGeometry::Volume(mesh) = &zone.geometry {
            h.write_str("volume");
            h.mesh(mesh);
        } else {
            h.write_value(&zone.geometry);
        }
    }
}
