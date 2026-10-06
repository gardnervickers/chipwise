{
  description = "Chipwise: feeds, speeds, and Fusion CAM tools";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-25.05";
  outputs = { self, nixpkgs }:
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
      devShells = each (system: let pkgs = import nixpkgs { inherit system; }; in {
        default = pkgs.mkShell { packages = [ (environment pkgs) pkgs.nodejs ]; };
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
