//! xplat diagnostic (side branch only). Meshes a STEP part and prints each
//! face's triangle range with an FNV-1a digest of its indices. With the
//! triangulate-diag patch applied and CHIPWISE_XPLAT_DIAG=1, the mesher also
//! prints each curved face's parameter scale and first five spade inputs as
//! f64 bit patterns on stderr.

fn main() {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "cam/samples/manifold.step".into());
    let bytes = std::fs::read(&path).expect("read the STEP file");
    let part = chipwise_cam::analyse_step(&bytes).expect("analyse the STEP file");
    let numbers = |key: &str| -> Vec<u64> {
        part.mesh[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_u64().unwrap())
            .collect()
    };
    let indices = numbers("indices");
    let ranges = part.mesh["faces"].as_array().unwrap();
    let total: u64 = ranges.iter().map(|range| range[1].as_u64().unwrap()).sum();
    // Face ranges count triangles, or index entries when they add up to them.
    let scale = if total as usize == indices.len() { 1 } else { 3 };
    for (face, range) in ranges.iter().enumerate() {
        let (first, count) = (range[0].as_u64().unwrap() as usize, range[1].as_u64().unwrap() as usize);
        let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
        for index in &indices[first * scale..(first + count) * scale] {
            for byte in index.to_le_bytes() {
                digest = (digest ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        println!("face {face} first {first} count {count} indices {digest:016x}");
    }
    let positions = part.mesh["positions"].as_array().unwrap();
    println!(
        "{path}: {} vertices, {} index entries, {} faces",
        positions.len() / 3,
        indices.len(),
        ranges.len()
    );
}
