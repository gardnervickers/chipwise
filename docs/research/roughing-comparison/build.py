"""Compile research tools outside the production workspace, using its locked crates."""

import json
import shutil
import subprocess
import sys
from pathlib import Path

src = Path(__file__).resolve().parent
out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
deps = {
    "chipwise_camcore",
    "chipwise_geom",
    "chipwise_kinematics",
    "chipwise_toolpath",
    "serde_json",
}
cmd = [
    "cargo",
    "build",
    "--locked",
    "--profile",
    "quick",
    "--message-format=json",
    "-p",
    "chipwise-camcore",
    "-p",
    "serde_json",
    "-p",
    "chipwise-adaptive",
]
libs = {}
for line in subprocess.check_output(cmd, text=True).splitlines():
    artifact = json.loads(line)
    name = artifact.get("target", {}).get("name")
    if name in deps:
        for filename in artifact["filenames"]:
            if filename.endswith(".rlib"):
                libs[name] = filename
    if name == "adaptive-drv" and artifact.get("executable"):
        shutil.copy2(artifact["executable"], out / "driver")
if libs.keys() != deps or not (out / "driver").exists():
    raise RuntimeError(f"Missing cargo artifacts: {deps - libs.keys()}")
rustc = ["rustc", "--edition", "2024", "-O"]
flags = ["-L", "dependency=" + str(Path(libs["chipwise_geom"]).parent)]
for name, filename in libs.items():
    flags.extend(["--extern", f"{name}={filename}"])
subprocess.run([*rustc, *flags, src / "timing.rs", "-o", out / "timing"], check=True)
subprocess.run(
    [*rustc, src.parent / "continuous-eval/replay.rs", "-o", out / "replay"], check=True
)
