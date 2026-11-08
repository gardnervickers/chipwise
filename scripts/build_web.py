#!/usr/bin/env python3
"""Build the browser app and pinned Rust/Specify WebAssembly into site/."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
SPECIFY_VERSION = "0.1.12"
SPECIFY_SHA256 = "4e66f12f8a78bd0ec96011dc922fa58796f5b782f1c870e468c0b9740297f616"
SPECIFY_UNIT_POLICY = "uniform-file-units-v1"
THREAD_FLAGS = [
    "-C", "target-feature=+atomics,+bulk-memory",
    "-C", "link-arg=--shared-memory", "-C", "link-arg=--max-memory=1073741824",
    "-C", "link-arg=--import-memory", "-C", "link-arg=--export=__wasm_init_tls",
    "-C", "link-arg=--export=__tls_size", "-C", "link-arg=--export=__tls_align",
    "-C", "link-arg=--export=__tls_base",
]


def copy_tree(source: Path, destination: Path) -> None:
    shutil.copytree(source, destination, dirs_exist_ok=True, ignore=shutil.ignore_patterns("*.test.*", "node_modules"))


def module_fingerprint(root: Path, *, include_tests: bool = False) -> str:
    digest = hashlib.sha256()
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root)
        if path.is_file() and "node_modules" not in relative.parts and (include_tests or ".test." not in path.name):
            digest.update(str(relative).encode() + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


def bundle_file_hashes(root: Path) -> dict[str, str]:
    return {str(path.relative_to(root)): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(root.rglob("*")) if path.is_file()}


def copy_specify_candidate(source: Path, destination: Path) -> dict:
    """Copy an explicit source-built extractor; this does not qualify its pair."""
    source = source.expanduser().resolve()
    manifest_path = source / "artifact-manifest.json"
    manifest_bytes = manifest_path.read_bytes()
    manifest = json.loads(manifest_bytes)
    files = manifest.get("files")
    required = {"specify_core_wasm.js", "specify_core_wasm_bg.wasm"}
    cohort = manifest.get("sourceCohortSha256")
    is_digest = lambda value: isinstance(value, str) and len(value) == 64 and all(char in "0123456789abcdef" for char in value)
    if (manifest.get("schemaVersion") != 1 or manifest.get("policy") != SPECIFY_UNIT_POLICY
            or not is_digest(cohort) or not isinstance(manifest.get("provenance"), dict)
            or not isinstance(files, dict) or not required.issubset(files)
            or any(not isinstance(name, str) or Path(name).name != name or name in {".", "..", "artifact-manifest.json"}
                   or not is_digest(digest) for name, digest in files.items())):
        raise SystemExit("Unsupported source-built Specify artifact manifest")
    if any(path.is_symlink() or path.is_dir() for path in source.iterdir()):
        raise SystemExit("Specify candidate must contain only direct regular files")
    actual = {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
              for path in source.iterdir() if path.name != "artifact-manifest.json" and path.is_file()}
    if actual != files:
        raise SystemExit("Specify candidate files differ from their manifest")
    destination.mkdir()
    for name in files:
        shutil.copy2(source / name, destination / name)
    (destination / "artifact-manifest.json").write_bytes(manifest_bytes)
    if (bundle_file_hashes(destination) != {**files, "artifact-manifest.json": hashlib.sha256(manifest_bytes).hexdigest()}
            or manifest_path.read_bytes() != manifest_bytes
            or any(hashlib.sha256((source / name).read_bytes()).hexdigest() != digest for name, digest in files.items())):
        raise SystemExit("Specify candidate changed during copying")
    return {
        "specify_wasm_sha256": files["specify_core_wasm_bg.wasm"],
        "specify_bindings_sha256": files["specify_core_wasm.js"],
        "specify_artifact_manifest_sha256": hashlib.sha256(manifest_bytes).hexdigest(),
        "specify_source_cohort_sha256": cohort,
        "specify_unit_policy": manifest["policy"],
        "specify_provenance": manifest["provenance"],
    }


def write_specify_identity(directory: Path, metadata: dict) -> None:
    """Record the actual packaged pair for the trusted static worker boundary."""
    identity = {}
    for filename, key, field in [
        ("specify_core_wasm.js", "specify_bindings_sha256", "bindingsSha256"),
        ("specify_core_wasm_bg.wasm", "specify_wasm_sha256", "wasmSha256"),
    ]:
        actual = hashlib.sha256((directory / filename).read_bytes()).hexdigest()
        if metadata.get(key) != actual:
            raise SystemExit(f"Specify pair differs from its build identity: {filename}")
        identity[field] = actual
    contents = "// Generated from the packaged pair; admission separately requires a reviewed contract.\n"
    contents += "export const SPECIFY_ARTIFACT_IDENTITY = Object.freeze(" + json.dumps(identity, sort_keys=True) + ");\n"
    (directory / "artifact-identity.js").write_text(contents)
    metadata["specify_identity_module_sha256"] = hashlib.sha256(contents.encode()).hexdigest()


def retain_source_tree(source: Path, label: str) -> str:
    identity = module_fingerprint(source, include_tests=True)
    destination = ROOT / ".cache/browser-source-snapshots" / f"{label}-{identity}"
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not destination.exists():
        with tempfile.TemporaryDirectory(prefix="source-", dir=destination.parent) as work_dir:
            copied = Path(work_dir) / "tree"
            shutil.copytree(source, copied, ignore=shutil.ignore_patterns("node_modules"))
            if module_fingerprint(copied, include_tests=True) != identity:
                raise SystemExit(f"Source/test cohort changed while copying: {label}")
            os.rename(copied, destination)
    if (module_fingerprint(source, include_tests=True) != identity
            or module_fingerprint(destination, include_tests=True) != identity):
        raise SystemExit(f"Source/test cohort is not stable: {label}")
    return str(destination.relative_to(ROOT))


def reuse_kernel(source: Path, destination: Path) -> dict:
    metadata = json.loads((source / "build-info.json").read_text())
    if not metadata.get("compute_artifacts") or not metadata.get("kernel_source_sha256"):
        raise SystemExit("The reused build must contain a real, identified compute kernel.")
    identities = [("step2cam/step2cam_bg.wasm", "wasm_sha256"), ("step2cam/step2cam.js", "bindings_sha256"),
                  ("specify/specify_core_wasm_bg.wasm", "specify_wasm_sha256"), ("specify/specify_core_wasm.js", "specify_bindings_sha256")]
    for path, key in identities:
        actual = hashlib.sha256((source / path).read_bytes()).hexdigest()
        expected = metadata.get(key)
        if (expected is None and key in {"wasm_sha256", "bindings_sha256"}) or (expected is not None and actual != expected):
            raise SystemExit(f"Reused kernel artifact does not match build identity: {path}")
        metadata[key] = actual
    for name in ["step2cam", "specify"]:
        copy_tree(source / name, destination / name)
    for path, key in identities:
        if hashlib.sha256((destination / path).read_bytes()).hexdigest() != metadata[key]:
            raise SystemExit(f"Reused kernel changed during copying: {path}")
    specify_manifest = metadata.get("specify_artifact_manifest_sha256")
    if specify_manifest is not None:
        for root in [source, destination]:
            if hashlib.sha256((root / "specify/artifact-manifest.json").read_bytes()).hexdigest() != specify_manifest:
                raise SystemExit("Reused Specify manifest differs from its build identity")
    bundle_hash = module_fingerprint(source / "step2cam")
    if metadata.get("bundle_sha256", bundle_hash) != bundle_hash or module_fingerprint(destination / "step2cam") != bundle_hash:
        raise SystemExit("Reused kernel helper bundle does not match its identity")
    metadata["bundle_sha256"] = bundle_hash
    declared_files = metadata.get("bundle_files_sha256")
    if declared_files is not None and bundle_file_hashes(source / "step2cam") != declared_files:
        raise SystemExit("Reused kernel files differ from the declared import graph")
    metadata["bundle_files_sha256"] = bundle_file_hashes(destination / "step2cam")
    if "threaded" in (metadata.get("variants") or {}):
        variant = metadata["variants"]["threaded"]
        directory = "step2cam-threaded"
        if module_fingerprint(source / directory) != variant["bundle_sha256"]:
            raise SystemExit("Reused threaded helper bundle does not match its identity")
        copy_tree(source / directory, destination / directory)
        if module_fingerprint(destination / directory) != variant["bundle_sha256"]:
            raise SystemExit("Threaded helper bundle changed during copying")
        declared_files = variant.get("bundle_files_sha256")
        if declared_files is not None and bundle_file_hashes(destination / directory) != declared_files:
            raise SystemExit("Threaded kernel files differ from the declared import graph")
    retained_keys = [
        "kernel_source_sha256", "source_snapshot", "engine_build_id", "wasm_sha256", "bindings_sha256", "validation_assets",
        "variants", "bundle_sha256", "bundle_files_sha256",
        "variant", "features", "compiler", "rustflags", "directory",
    ]
    retained_keys.extend(key for key in metadata if key.startswith("specify_"))
    return {key: metadata[key] for key in retained_keys if key in metadata}


def kernel_fingerprint(root: Path = ROOT) -> str:
    digest = hashlib.sha256()
    files = [root / name for name in ["Cargo.toml", "Cargo.lock", "rust/Cargo.toml", "rust/camlib-wasm32.patch", "upstream-sources.json"]]
    files.extend((root / "patches").glob("camlib-*.patch"))
    files.extend(path for path in (root / "rust/src").rglob("*") if path.is_file())
    files.extend(path for path in (root / "crates/chipwise-feeds/src").rglob("*") if path.is_file())
    files.append(root / "crates/chipwise-feeds/Cargo.toml")
    for path in sorted(files):
        digest.update(str(path.relative_to(root)).encode() + b"\0")
        digest.update(path.read_bytes() + b"\0")
    return digest.hexdigest()


def validation_assets(root: Path) -> dict[str, str]:
    paths = [root / "scripts/generate-rust-feeds-fixtures.py", root / "crates/chipwise-feeds/examples/dispatch_json.rs"]
    pipeline_runner = root / "rust/examples/feeds_pipeline_json.rs"
    if pipeline_runner.is_file():
        paths.append(pipeline_runner)
    paths.extend(path for path in (root / "tests/fixtures/rust-feeds").rglob("*") if path.is_file())
    return {str(path.relative_to(root)): hashlib.sha256(path.read_bytes()).hexdigest() for path in sorted(paths)}


def vendor_snapshot() -> Path:
    source = ROOT / "vendor/camlib"
    stamp_bytes = (source / ".chipwise-source.json").read_bytes()
    stamp = json.loads(stamp_bytes)
    identity = hashlib.sha256(stamp_bytes).hexdigest()
    destination = ROOT / ".cache/vendor-snapshots" / identity
    destination.parent.mkdir(parents=True, exist_ok=True)
    if not destination.exists():
        with tempfile.TemporaryDirectory(prefix="camlib-", dir=destination.parent) as work_dir:
            copied = Path(work_dir) / "source"
            shutil.copytree(source, copied, ignore=shutil.ignore_patterns("target"))
            os.rename(copied, destination)
    actual = {str(path.relative_to(destination)): hashlib.sha256(path.read_bytes()).hexdigest()
              for path in destination.rglob("*") if path.is_file() and path.name != ".chipwise-source.json"}
    if actual != stamp["files"] or (destination / ".chipwise-source.json").read_bytes() != stamp_bytes:
        raise SystemExit(f"Immutable camlib source differs from its verified manifest: {destination}")
    return destination


def snapshot_kernel(destination: Path) -> tuple[str, dict[str, str]]:
    before = kernel_fingerprint()
    assets = validation_assets(ROOT)
    destination.mkdir()
    for name in ["Cargo.toml", "Cargo.lock", "upstream-sources.json"]:
        shutil.copy2(ROOT / name, destination / name)
    for name in ["rust", "crates"]:
        copy_tree(ROOT / name, destination / name)
    if (ROOT / "patches").is_dir():
        copy_tree(ROOT / "patches", destination / "patches")
    (destination / "scripts").mkdir()
    shutil.copy2(ROOT / "scripts/generate-rust-feeds-fixtures.py", destination / "scripts/generate-rust-feeds-fixtures.py")
    copy_tree(ROOT / "tests/fixtures/rust-feeds", destination / "tests/fixtures/rust-feeds")
    (destination / "vendor").mkdir()
    (destination / "vendor/camlib").symlink_to(vendor_snapshot(), target_is_directory=True)
    if (kernel_fingerprint() != before or kernel_fingerprint(destination) != before
            or validation_assets(ROOT) != assets or validation_assets(destination) != assets):
        raise SystemExit("Rust sources changed while copying the build snapshot; retry.")
    return before, assets


def specify(destination: Path) -> None:
    cache = ROOT / ".cache/upstream"
    cache.mkdir(parents=True, exist_ok=True)
    name = f"specify-core-wasm-{SPECIFY_VERSION}.tgz"
    archive = cache / name
    if not archive.exists():
        url = f"https://github.com/pzfreo/specify-core/releases/download/v{SPECIFY_VERSION}/{name}"
        with urllib.request.urlopen(url) as response, archive.with_suffix(".download").open("wb") as output:
            shutil.copyfileobj(response, output)
        os.replace(archive.with_suffix(".download"), archive)
    actual = hashlib.sha256(archive.read_bytes()).hexdigest()
    if actual != SPECIFY_SHA256:
        raise SystemExit(f"specify-core archive checksum mismatch: {actual}")
    with tempfile.TemporaryDirectory(prefix="specify-") as work_dir:
        work = Path(work_dir)
        with tarfile.open(archive) as bundle:
            bundle.extractall(work, filter="data")
        destination.mkdir()
        for filename in ["specify_core_wasm.js", "specify_core_wasm_bg.wasm"]:
            shutil.copy2(work / "pkg" / filename, destination / filename)
        for license_path in work.rglob("LICENSE*"):
            if license_path.is_file():
                shutil.copy2(license_path, destination / license_path.name)


def compile_variant(kernel: Path, destination: Path, source_hash: str, variant: str,
                    features: list[str], compiler: str) -> dict:
    threaded = variant == "threaded"
    flags = THREAD_FLAGS if threaded else []
    identity = {
        "kernel": source_hash, "compiler": compiler, "target": "wasm32-unknown-unknown",
        "variant": variant, "features": sorted(features), "rustflags": flags,
        "build_std": ["panic_abort", "std"] if threaded else [],
    }
    build_id = hashlib.sha256(json.dumps(identity, sort_keys=True).encode()).hexdigest()
    command = ["wasm-pack", "build", str(kernel / "rust"), "--release", "--target", "web",
               "--no-typescript", "--no-pack", "--out-dir", str(destination)]
    if threaded:
        command.append("--no-opt")
    command.extend(["--", "--locked"])
    if features:
        command.extend(["--features", ",".join(features)])
    if threaded:
        command.extend(["-Z", "build-std=panic_abort,std"])
    environment = {**os.environ, "CARGO_TARGET_DIR": str(ROOT / ("target-threaded" if threaded else "target")),
                   "CHIPWISE_ENGINE_BUILD_ID": build_id, "CHIPWISE_ENGINE_VARIANT": variant}
    environment.pop("RUSTFLAGS", None)
    environment.pop("CARGO_ENCODED_RUSTFLAGS", None)
    if flags:
        environment["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    preflight = ["cargo", "check", "--release", "--locked", "--package", "step2cam", "--target", "wasm32-unknown-unknown"]
    if features:
        preflight.extend(["--features", ",".join(features)])
    if threaded:
        preflight.extend(["-Z", "build-std=panic_abort,std"])
    subprocess.run(preflight, cwd=kernel, env=environment, check=True)
    subprocess.run(command, cwd=kernel, env=environment, check=True)
    helper_path = None
    if threaded:
        helpers = list(destination.glob("snippets/wasm-bindgen-rayon-*/src/workerHelpers.no-bundler.js"))
        if len(helpers) != 1:
            raise SystemExit("Expected one pinned Rayon child-worker helper")
        helper = helpers[0]
        source = json.loads((kernel / "upstream-sources.json").read_text())["wasm_bindgen_rayon"]
        original = helper.read_text()
        if hashlib.sha256(original.encode()).hexdigest() != source["original_helper_normalized_sha256"]:
            raise SystemExit("Rayon worker helper differs from the reviewed upstream version")
        patch = kernel / source["worker_helper_patch"]
        if hashlib.sha256(patch.read_bytes()).hexdigest() != source["worker_helper_patch_sha256"]:
            raise SystemExit("Rayon ownership patch differs from declared provenance")
        helper.write_text(original)  # Normalize upstream CRLF before applying the reviewed text patch.
        subprocess.run(["patch", "-p1", "--batch", "--forward", "-i", str(patch)], cwd=helper.parent, check=True)
        helper_path = str(helper.relative_to(destination))
    bindings = (destination / "step2cam.js").read_text()
    required = ["create_job", "run_task", "finish_job", "verify_motion", "feeds_operation"]
    if threaded:
        required.append("initThreadPool")
    missing = [name for name in required if f"export function {name}(" not in bindings and f"export async function {name}(" not in bindings]
    if missing:
        raise SystemExit(f"Browser compute exports are missing: {', '.join(missing)}")
    return {"engine_build_id": build_id, "variant": variant, "directory": destination.name, "features": sorted(features),
            "compiler": compiler, "rustflags": flags,
            "bundle_sha256": module_fingerprint(destination),
            "bundle_files_sha256": bundle_file_hashes(destination),
            **({"worker_helpers": helper_path, "worker_helper_sha256": hashlib.sha256((destination / helper_path).read_bytes()).hexdigest(),
                "owned_worker_factory_required": True} if helper_path else {}),
            "wasm_sha256": hashlib.sha256((destination / "step2cam_bg.wasm").read_bytes()).hexdigest(),
            "bindings_sha256": hashlib.sha256((destination / "step2cam.js").read_bytes()).hexdigest()}


def build() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", action="store_true", help="build the preserved upstream browser reference")
    parser.add_argument("--ui-only", action="store_true", help="preview fixture UI without building compute artifacts")
    parser.add_argument("--output", type=Path, default=ROOT / "site", help="generated output beneath .cache/ or the default site/")
    parser.add_argument("--kernel-from", type=Path, help="reuse an existing identified kernel while integrating UI/runtime modules")
    parser.add_argument("--specify-from", type=Path, help="explicitly pair a source-built Specify candidate artifact manifest; does not qualify or enable generic import")
    parser.add_argument("--streaming", action="store_true", help="enable the optional provisional-streaming feature")
    parser.add_argument("--threaded", action="store_true", help="also build the opt-in atomics/Rayon variant (use nix develop .#threaded)")
    args = parser.parse_args()
    if args.ui_only and args.kernel_from:
        parser.error("--ui-only and --kernel-from cannot be combined")
    if args.ui_only and args.specify_from:
        parser.error("--specify-from requires real compute artifacts")
    if (args.ui_only or args.kernel_from) and (args.streaming or args.threaded):
        parser.error("--streaming and --threaded require a source build")
    compiler = subprocess.check_output(["rustc", "--version", "--verbose"], text=True) if not (args.ui_only or args.kernel_from) else ""
    if args.threaded and "nightly" not in compiler:
        parser.error("--threaded requires the pinned nightly shell: nix develop .#threaded -c scripts/build-web.sh --threaded")
    source = ROOT / ("demo" if args.reference else "apps/web")
    if not (source / "index.html").is_file():
        raise SystemExit(f"Browser UI is not present at {source}; use --reference for the upstream app.")
    if not args.ui_only and not args.kernel_from:
        subprocess.run([str(ROOT / "rust/fetch-camlib.sh")], cwd=ROOT, check=True)
    destination = args.output.expanduser().resolve()
    if destination != ROOT / "site" and ROOT / ".cache" not in destination.parents:
        raise SystemExit("Build output must be site/ or a generated directory beneath .cache/.")
    destination.parent.mkdir(parents=True, exist_ok=True)
    staging = ROOT / ".cache/build"
    staging.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="site-", dir=staging) as work_dir:
        output = Path(work_dir) / "site"
        output.mkdir()
        ui_fingerprint = module_fingerprint(source)
        copy_tree(source, output)
        if module_fingerprint(source) != ui_fingerprint or module_fingerprint(output) != ui_fingerprint:
            raise SystemExit("UI sources changed during copying; retry after the handoff.")
        ui_snapshot = retain_source_tree(source, "reference-ui" if args.reference else "ui")
        modules = {}
        module_snapshots = {}
        for source_name, target_name in [("browser-compute", "compute"), ("project", "project"), ("features", "features")]:
            package = ROOT / "packages" / source_name
            if package.is_dir():
                modules[target_name] = module_fingerprint(package)
                copy_tree(package, output / target_name)
                if module_fingerprint(package) != modules[target_name] or module_fingerprint(output / target_name) != modules[target_name]:
                    raise SystemExit(f"Runtime module changed during copying: {source_name}")
                module_snapshots[target_name] = retain_source_tree(package, target_name)
                if module_fingerprint(ROOT / module_snapshots[target_name]) != modules[target_name]:
                    raise SystemExit(f"Source/test cohort differs from shipped module: {source_name}")
        metadata = {}
        provenance_source = ROOT / "upstream-sources.json"
        if args.kernel_from:
            reused = args.kernel_from.expanduser().resolve()
            metadata = reuse_kernel(reused, output)
            provenance_source = reused / "upstream-sources.json"
        elif not args.ui_only:
            kernel = Path(work_dir) / "kernel"
            before, assets = snapshot_kernel(kernel)
            assets_digest = hashlib.sha256(json.dumps(assets, sort_keys=True).encode()).hexdigest()
            retained = ROOT / ".cache/kernel-snapshots" / f"{before}-{assets_digest[:16]}"
            retained.parent.mkdir(parents=True, exist_ok=True)
            if retained.exists():
                if kernel_fingerprint(retained) != before:
                    raise SystemExit(f"Retained kernel snapshot was edited: {retained}")
                if validation_assets(retained) != assets:
                    raise SystemExit(f"Retained validation inputs were edited: {retained}")
                shutil.rmtree(kernel)
            else:
                os.rename(kernel, retained)
            kernel = retained
            provenance_source = kernel / "upstream-sources.json"
            print(f"Building immutable kernel snapshot {before} at {kernel}", flush=True)
            features = ["provisional-streaming"] if args.streaming else []
            variants = {"single": compile_variant(kernel, output / "step2cam", before, "single", features, compiler)}
            if args.threaded:
                variants["threaded"] = compile_variant(kernel, output / "step2cam-threaded", before, "threaded", features + ["wasm-threads"], compiler)
            metadata = {
                **variants["single"],
                "kernel_source_sha256": before,
                "source_snapshot": str(kernel.relative_to(ROOT)),
                "variants": variants,
                "validation_assets": assets,
            }
            if not args.specify_from:
                specify(output / "specify")
                metadata.update({
                    "specify_wasm_sha256": hashlib.sha256((output / "specify/specify_core_wasm_bg.wasm").read_bytes()).hexdigest(),
                    "specify_bindings_sha256": hashlib.sha256((output / "specify/specify_core_wasm.js").read_bytes()).hexdigest(),
                })
        if args.specify_from:
            # The CAM binary retains its original identity and dependency closure.
            # This explicit override changes only the separately built extractor.
            if (output / "specify").exists():
                shutil.rmtree(output / "specify")
            for key in list(metadata):
                if key.startswith("specify_"):
                    del metadata[key]
            metadata.update(copy_specify_candidate(args.specify_from, output / "specify"))
        if not args.ui_only:
            write_specify_identity(output / "specify", metadata)
        shutil.copy2(ROOT / "tests/fixtures/plate.step", output / "plate.step")
        for name in ["plate.analysis.json", "plate.mesh.json"]:
            shutil.copy2(ROOT / "tests/fixtures" / name, output / name)
        copy_tree(ROOT / "tests/fixtures/browser-cam", output / "samples")
        shutil.copy2(ROOT / "demo/tools.json", output / "tools.json")
        copy_tree(ROOT / "licenses", output / "licenses")
        if (ROOT / "vendor/camlib/LICENSE").is_file():
            shutil.copy2(ROOT / "vendor/camlib/LICENSE", output / "licenses/camlib-MIT.txt")
        provenance = json.loads(provenance_source.read_text())
        if args.specify_from:
            provenance["specify_core"]["active_artifact"] = {
                "origin": "explicit-pinned-source-build",
                **{key: value for key, value in metadata.items()
                   if key.startswith("specify_") and key != "specify_identity_module_sha256"},
            }
        (output / "upstream-sources.json").write_text(json.dumps(provenance, indent=2) + "\n")
        (output / "build-info.json").write_text(json.dumps({
            **metadata,
            "compute_artifacts": not args.ui_only,
            "reference": args.reference,
            "ui_source_sha256": ui_fingerprint,
            "ui_source_snapshot": ui_snapshot,
            "module_source_sha256": modules,
            "module_source_snapshots": module_snapshots,
        }) + "\n")
        # Replace only generated output, and only after the whole build succeeds.
        if destination.is_symlink():
            raise SystemExit("Refusing to replace a symlink at site/")
        if destination.exists():
            if not (destination / "build-info.json").is_file():
                raise SystemExit(f"Refusing to replace an unmarked output directory: {destination}")
            shutil.rmtree(destination)
        os.rename(output, destination)
    print(f"Built {destination}. Serve with: python3 scripts/serve-web.py --directory {destination}")


if __name__ == "__main__":
    build()
