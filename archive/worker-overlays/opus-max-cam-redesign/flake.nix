{
  description = "Chipwise: browser CAM and machine-aware Rust feeds engine";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.05";
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  outputs = { self, nixpkgs, rust-overlay }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      each = nixpkgs.lib.genAttrs systems;
      environment = pkgs: pkgs.python3.withPackages (ps: with ps; [ pyyaml textual pytest pytest-asyncio setuptools build ]);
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
        rust = pkgs.rust-bin.stable."1.91.1".default.override {
          targets = [ "wasm32-unknown-unknown" ];
        };
        threadedRust = pkgs.rust-bin.nightly."2025-11-15".default.override {
          extensions = [ "rust-src" ];
          targets = [ "wasm32-unknown-unknown" ];
        };
        tools = [ (environment pkgs) pkgs.nodejs pkgs.wasm-pack pkgs.pkg-config pkgs.patch pkgs.curl ];
      in {
        default = pkgs.mkShell {
          packages = tools ++ [ rust ];
        };
        threaded = pkgs.mkShell {
          packages = tools ++ [ threadedRust ];
        };
      });
      packages = each (system: let pkgs = import nixpkgs { inherit system; }; python = environment pkgs; in
        builtins.mapAttrs (name: module: pkgs.writeShellApplication {
          inherit name;
          text = ''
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
