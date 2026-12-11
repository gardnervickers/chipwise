#!/usr/bin/env python3
"""Check dependency direction for Chipwise workspace crates."""

import argparse
from pathlib import Path
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
TIERS = ("foundation", "library", "strategy", "harness", "app")
PEER_TIERS = ("foundation", "app")
DEPENDENCY_SECTIONS = ("dependencies", "build-dependencies", "dev-dependencies")


def load_toml(path):
    with path.open("rb") as stream:
        return tomllib.load(stream)


def dependencies(manifest):
    for kind in DEPENDENCY_SECTIONS:
        for alias, spec in manifest.get(kind, {}).items():
            yield kind, kind, alias, spec
    for target, tables in manifest.get("target", {}).items():
        for kind in DEPENDENCY_SECTIONS:
            for alias, spec in tables.get(kind, {}).items():
                yield f"target.{target}.{kind}", kind, alias, spec


def layer_errors(root):
    entries = load_toml(root / "crates/layers.toml")["crates"]
    layers = {}
    for name, entry in sorted(entries.items()):
        rank = entry.get("rank") if isinstance(entry, dict) else None
        tier = entry.get("tier") if isinstance(entry, dict) else None
        if type(rank) is not int or rank <= 0 or tier not in TIERS:
            yield f"{name} [crates/layers.toml]: add a positive integer rank and a valid tier"
        else:
            layers[name] = rank, tier

    workspace = load_toml(root / "Cargo.toml").get("workspace", {})
    shared = workspace.get("dependencies", {})
    for path in sorted((root / "crates").glob("chipwise*/Cargo.toml")):
        manifest = load_toml(path)
        crate = manifest["package"]["name"]
        if crate not in entries:
            yield f"{crate} [package]: add it to crates/layers.toml"
        for section, kind, alias, spec in dependencies(manifest):
            if isinstance(spec, dict) and spec.get("workspace") is True:
                if alias not in shared:
                    yield f"{crate} [{section}] -> {alias}: missing from [workspace.dependencies]"
                    continue
                spec = shared[alias]
            dependency = spec.get("package", alias) if isinstance(spec, dict) else alias
            if dependency != "chipwise" and not dependency.startswith("chipwise-"):
                continue

            edge = f"{crate} [{section}] -> {dependency}"
            if dependency != alias:
                edge += f" (as {alias})"
            if dependency not in entries:
                yield f"{edge}: add the dependency to crates/layers.toml"
            if crate not in layers or dependency not in layers:
                continue

            rank, tier = layers[crate]
            required_rank, required_tier = layers[dependency]
            if tier == "strategy" and required_tier == "strategy":
                yield f"{edge}: strategy crates cannot depend on strategy crates"
            elif crate == "chipwise-camcheck" and required_tier in ("strategy", "app"):
                yield f"{edge}: chipwise-camcheck cannot depend on strategy or app crates"
            elif tier == "strategy" and dependency == "chipwise-camcheck" and kind == "dev-dependencies":
                continue
            elif required_rank > rank:
                yield f"{edge}: cannot depend on higher rank {required_rank} from rank {rank}"
            elif required_rank == rank and tier not in PEER_TIERS:
                yield f"{edge}: tier {tier} does not allow equal-rank dependencies"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=ROOT)
    args = parser.parse_args()
    try:
        errors = list(layer_errors(args.root))
    except (OSError, KeyError, tomllib.TOMLDecodeError) as error:
        print(f"Cannot check crate layers: {error}", file=sys.stderr)
        return 1
    for error in errors:
        print(error, file=sys.stderr)
    return int(bool(errors))


if __name__ == "__main__":
    sys.exit(main())
