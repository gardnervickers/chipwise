use chipwise_geom::TriMesh;
use flate2::read::GzDecoder;
use std::io::Read;

pub fn mold() -> TriMesh {
    let compressed = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../chipwise-geom/tests/fixtures/mesh/mold.json.gz"
    ));
    let mut decoder = GzDecoder::new(compressed.as_slice());
    let mut json = Vec::new();
    decoder.read_to_end(&mut json).unwrap();
    serde_json::from_slice(&json).unwrap()
}

pub struct Seed(pub u64);

impl Seed {
    pub fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1_u64 << 53) as f64
    }
}
