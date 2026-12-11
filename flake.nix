{
  description = "Chipwise: native Rust feeds, speeds, and STEP CAM";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.05";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      each = nixpkgs.lib.genAttrs systems;
      environment = pkgs: extra: pkgs.python3.withPackages (ps:
        (with ps; [ pyyaml textual pytest pytest-asyncio setuptools build wheel ]) ++ extra ps);
      commands = {
        chipwise = "cli";
        chipwise-agent = "agent_cli";
        chipwise-recipes = "recipe_cli";
        chipwise-tui = "tui";
        mymill-feeds = "cli";
        mymill-feeds-agent = "agent_cli";
        mymill-fusion-recipes = "recipe_cli";
        mymill-feeds-tui = "tui";
      };
    in {
      devShells = each (system: let
        pkgs = import nixpkgs { inherit system; overlays = [ rust-overlay.overlays.default ]; };
        rust = pkgs.rust-bin.stable."1.98.1".default;
        shell = extra: pkgs.mkShell {
          packages = [ (environment pkgs extra) pkgs.nodejs pkgs.esbuild pkgs.typescript pkgs.lsof pkgs.cargo-nextest rust ];
          # Several lanes share each host, so every shell caps Cargo build and
          # Rust test parallelism. Set either variable to override it.
          shellHook = ''
            export CARGO_BUILD_JOBS="''${CARGO_BUILD_JOBS:-8}"
            export RUST_TEST_THREADS="''${RUST_TEST_THREADS:-8}"
          '';
        };
      in {
        default = shell (_: [ ]);
        # The OCC bindings import NumPy without declaring it as a propagated dependency.
        trials = shell (ps: [ ps.numpy ps.pythonocc-core ]);
      });
      packages = each (system: let
        pkgs = import nixpkgs { inherit system; overlays = [ rust-overlay.overlays.default ]; };
        python = environment pkgs (_: [ ]);
        feeds = pkgs.callPackage ./nix/feeds.nix { };
      in
        builtins.mapAttrs (name: module: pkgs.writeShellApplication {
          inherit name;
          text = ''
            export FUSION_CAM_FEEDS_NATIVE="''${FUSION_CAM_FEEDS_NATIVE-${feeds}/bin/chipwise-feeds-native}"
            export PYTHONSAFEPATH=1
            export PYTHONPATH=${./.}:"''${PYTHONPATH:-}"
            exec ${python}/bin/python -m mymill_feeds.${module} "$@"
          '';
        }) commands);
      apps = each (system: builtins.mapAttrs (name: _: {
        type = "app";
        program = "${self.packages.${system}.${name}}/bin/${name}";
      }) commands);
    };
}
