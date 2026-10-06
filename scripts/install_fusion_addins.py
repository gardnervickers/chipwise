"""Register both add-ins from this checkout; preserve previous installations."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config-root", type=Path, required=True)
    parser.add_argument("--python", type=Path, help="Existing Python with PyYAML; otherwise create a pinned Nix runtime")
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
    args.addins_dir.mkdir(parents=True, exist_ok=True)
    for name in ("MymillCuttingData", "MymillRecipeGenerator"):
        source = repo/"fusion_addins"/name
        (source/"runtime.json").write_text(json.dumps({"repo":str(repo), "python":str(python), "config_root":str(config)}, indent=2)+"\n")
        dest = args.addins_dir/name
        if dest.is_symlink() and os.readlink(dest) == str(source):
            print(f"Already registered: {dest} -> {source}")
            continue
        if dest.exists() or dest.is_symlink():
            backup_dir = args.addins_dir.parent/"AddInBackups"
            backup_dir.mkdir(parents=True, exist_ok=True)
            backup = backup_dir/(name+f".pre-migration-{time.time_ns()}")
            dest.rename(backup)
            print(f"Backup: {backup}")
        temporary = dest.with_name(name+f".install-{os.getpid()}")
        temporary.symlink_to(source, target_is_directory=True)
        temporary.replace(dest)
        print(f"Registered: {dest} -> {source}")
    print("Restart/reload both add-ins in Fusion to replace code already loaded in memory.")

if __name__ == "__main__":
    main()
