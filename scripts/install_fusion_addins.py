"""Configure both add-ins in this checkout for Fusion to load from their folders."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config-root", type=Path, required=True)
    parser.add_argument("--python", type=Path, help="Existing Python with PyYAML; otherwise create a pinned Nix runtime")
    parser.add_argument("--native", type=Path, help="Existing chipwise-feeds-native binary; otherwise build it with the project Nix shell")
    parser.add_argument("--addins-dir", type=Path, default=Path.home()/"Library/Application Support/Autodesk/Autodesk Fusion 360/API/AddIns")
    args = parser.parse_args()
    repo = Path(__file__).resolve().parents[1]
    config = args.config_root.expanduser().resolve()
    if not (config / "mymill_feeds/profiles").is_dir():
        parser.error("config-root must contain mymill_feeds/profiles")
    python = args.python
    if python is None:
        result = subprocess.run(["nix", "develop", "--profile", str(repo/".runtime"), "--command", "python", "-c", "import sys;print(sys.executable)"], cwd=repo, text=True, capture_output=True, check=True)
        python = Path(result.stdout.strip().splitlines()[-1])
    subprocess.run([str(python), "-c", "import yaml"], check=True)
    native = args.native.expanduser().resolve() if args.native else repo / "target/release/chipwise-feeds-native"
    if args.native is None:
        subprocess.run([str(python), str(repo / "cam/scripts/fetch_camlib.py")], cwd=repo, check=True)
        subprocess.run(["nix", "develop", "-c", "cargo", "build", "--locked", "--release", "-p", "chipwise-feeds",
                        "--bin", "chipwise-feeds-native", "--target-dir", str(repo / "target")], cwd=repo, check=True)
    sys.path.insert(0, str(repo))
    from mymill_feeds.native_backend import NativeCalculator, source_digest
    native_hash = hashlib.sha256(native.read_bytes()).hexdigest()
    probe = NativeCalculator(native, expected_binary_hash=native_hash, timeout=10)
    try:
        answer = probe.dispatch("operation_mode_capabilities", {"operation": "adaptive2d", "cutter_family": "flat_endmill"})
        if not answer["ok"]:
            raise RuntimeError("Native calculator compatibility probe failed")
    finally:
        probe.close()
    for name in ("MymillCuttingData", "MymillRecipeGenerator"):
        source = repo/"fusion_addins"/name
        (source/"runtime.json").write_text(json.dumps({"repo":str(repo), "python":str(python), "config_root":str(config),
            "native":str(native), "native_sha256":native_hash, "native_source_sha256":source_digest(repo)}, indent=2)+"\n")
        print(f"Configured: {source/'runtime.json'}")
        # Fusion follows a symlink in its AddIns folder and lists the target as a
        # second add-in, so the add-ins are registered by folder instead of linked.
        link = args.addins_dir/name
        if link.is_symlink() and Path(os.readlink(link)).resolve() == source.resolve():
            link.unlink()
            print(f"Removed old symlink: {link}")
    print("If they are not listed yet, add each folder once in Fusion: Utilities > Add-Ins > Scripts and Add-Ins > + (add-in folder):")
    for name in ("MymillCuttingData", "MymillRecipeGenerator"):
        print(f"  {repo/'fusion_addins'/name}")
    print("Restart/reload both add-ins in Fusion to replace code already loaded in memory.")

if __name__ == "__main__":
    main()
