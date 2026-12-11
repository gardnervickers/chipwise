# Select the feeds dependencies from the same lock without fetching CAM.
{ lib, stdenv, rust-bin, rustPlatform }:
let
  lock = builtins.fromTOML (builtins.readFile ../Cargo.lock);
  byName = lib.groupBy (p: p.name) lock.package;
  package = spec:
    let
      parts = lib.splitString " " spec;
      matches = byName.${builtins.head parts};
    in lib.findSingle (p: builtins.length parts == 1 || p.version == builtins.elemAt parts 1)
      (throw "Missing ${spec} in Cargo.lock") (throw "Ambiguous ${spec} in Cargo.lock") matches;
  closure = builtins.genericClosure {
    startSet = [{ key = "chipwise-feeds"; }];
    operator = item: map (key: { inherit key; }) ((package item.key).dependencies or []);
  };
  sources = builtins.filter (p: p ? source) (map (item: package item.key) closure);
  lockFileContents = "version = 4\n" + lib.concatMapStrings (p: ''
    [[package]]
    name = "${p.name}"
    version = "${p.version}"
    source = "${p.source}"
    checksum = "${p.checksum}"
  '') sources;
in stdenv.mkDerivation {
  pname = "chipwise-feeds-native";
  version = (package "chipwise-feeds").version;
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [ ../Cargo.lock ../Cargo.toml ../crates/chipwise-feeds ../crates/chipwise-trig ];
  };
  cargoDeps = rustPlatform.importCargoLock { inherit lockFileContents; };
  nativeBuildInputs = [ rust-bin.stable."1.98.1".default ];
  # Resolve the symlink in build.rs so the protocol fingerprint still covers
  # the unmodified workspace manifest and lock file.
  buildPhase = ''
    mkdir -p standalone/crates .cargo
    cat > .cargo/config.toml <<EOF
    [source.crates-io]
    replace-with = "vendored-sources"
    [source.vendored-sources]
    directory = "$cargoDeps"
    EOF
    ln -s ../../crates/chipwise-feeds standalone/crates/chipwise-feeds
    ln -s ../../crates/chipwise-trig standalone/crates/chipwise-trig
    sed 's|^members = .*|members = ["crates/chipwise-feeds", "crates/chipwise-trig"]|' Cargo.toml > standalone/Cargo.toml
    cp Cargo.lock standalone/
    cargo build --offline --release --manifest-path standalone/Cargo.toml --bin chipwise-feeds-native
  '';
  installPhase = ''
    install -Dm755 standalone/target/release/chipwise-feeds-native "$out/bin/chipwise-feeds-native"
  '';
}
