# Mold mesh fixture

`mold-mesh.json` contains 8,871 indexed triangles from all 29 faces of `cam/samples/mold.step`, tessellated using the pinned vendored specify-core (commit `70f0496286b3a7c5c4cd435588a5490bd1b97a75`). The face mesher is the same one the Chipwise STEP importer calls, with a 0.04 mm requested deflection and coordinates rounded to 0.0001 mm. The fixture is checked in so the standalone spike has only its documented dependencies and builds the level polygons from one reproducible mesh. The JSON binding includes the source STEP SHA-256 (`55aab00396bdb3ae5b85a54895688425cc493879638a29affc00f8324535b96c`).

To regenerate from the repository root after materializing the pinned vendor sources, run the commands below inside `nix develop`. The temporary package only exists to access the vendored tessellation API.

```sh
root="$PWD"
spike="$root/cam/spikes/s2-adaptive"
mesh_project=$(mktemp -d)
mkdir "$mesh_project/src"
cp "$spike/fixtures/mold_mesh_source.rs" "$mesh_project/src/main.rs"
cat > "$mesh_project/Cargo.toml" <<TOML
[package]
name = "s2-step-fixture"
version = "0.1.0"
edition = "2024"
[workspace]
[dependencies]
specify-core = { path = "$root/cam/vendor/specify-core", default-features = false }
serde_json = "1"
TOML
cargo run --release --manifest-path "$mesh_project/Cargo.toml" \
  --target-dir "$spike/target/mesh-generator" -- "$root/cam/samples/mold.step" \
  > "$mesh_project/mold-mesh.json" && cp "$mesh_project/mold-mesh.json" "$spike/fixtures/"
```

On the spike host, PATH Cargo's default GCC linker could not find macOS `libiconv`. Run the generator in the dev shell or set `CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=/usr/bin/clang` for the generator when using PATH Cargo on that host.
