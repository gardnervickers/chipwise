#!/usr/bin/env python3
"""Build the S5 link and prepared-posting bridge in a fresh scratch directory."""

import argparse
import os
from pathlib import Path
import re
import subprocess
import tarfile


SPIKE_REF = "3c1a318abc8f3171d2c507400dde4f2c4b076b44"
APP_REF = "3433b29ebd91fbf06df191175552b8a89569fe2a"
SPIKE_PATH = "cam/spikes/s5-front"


def archive(repo, revision, destination, paths=(), transforms=None):
    transformations = dict(transforms or {})
    destination.mkdir()
    with subprocess.Popen(
        ["git", "-C", str(repo), "archive", revision, *paths], stdout=subprocess.PIPE
    ) as process:
        with tarfile.open(fileobj=process.stdout, mode="r|") as stream:
            for member in stream:
                transform = transformations.pop(member.name, None)
                if transform is None:
                    stream.extract(member, destination, filter="data")
                    continue
                original = stream.extractfile(member).read().decode()
                output = destination / member.name
                output.parent.mkdir(parents=True, exist_ok=True)
                output.write_text(transform(original), encoding="utf-8")
        if process.wait():
            raise RuntimeError(f"Could not archive {revision}")
    if transformations:
        raise RuntimeError(f"Archive lacks expected files {', '.join(transformations)}")


def replace_once(source, old, new):
    if source.count(old) != 1:
        raise RuntimeError(f"Pinned S5 hook changed at {old.strip()!r}")
    return source.replace(old, new, 1)


def main_source(source):
    return replace_once(
        source,
        '        [command, step, out] if command == Path::new("plan-native") => native::run(step, out),',
        '''        [command, step, out] if command == Path::new("post-flow") => native::run(step, out),
        [command, sections, raw, out] if command == Path::new("link-flow") => {
            plan::motion::s6::run(sections, raw, out)
        }''',
    )


def native_source(source):
    source = replace_once(source, "mod floor;\n", "mod s6_replay;\n")
    start = source.index("/// One chronological level")
    end = source.index("struct Adapter", start)
    source = source[:start] + source[end:]
    source = replace_once(source, "            planner: &Wavefront,\n", "")
    source = replace_once(source, "    planner: &'a dyn LevelPlanner,\n", "")
    source = replace_once(source, "    eval,\n    plan::{self, FrontMode, Planned},\n    section::Level,\n", "")
    source = replace_once(source, "            let mut level =", "            let level =")
    source = replace_once(source, 'format!("level-{index}.json")', 'format!("native-level-{index}.json")')
    start = source.index("            let exterior_approach =")
    end = source.index("            let transfer = poses::append(", start)
    source = source[:start] + '''            let receipt = s6_replay::Receipt::read(self.out, &level)?;
            if receipt.after_path.is_empty() {
                continue;
            }
            #[cfg(feature = "prepared-native")]
            if let Some(prepared) = prepared.as_deref_mut() {
                prepared.bridge(
                    index,
                    passes.len(),
                    &receipt.after_path,
                    &self.recipe.frame,
                    stock,
                    self.clearance_margin,
                )?;
            }
            receipt.commit_sweeps(stock);
''' + source[end:]
    source = source.replace("&plan.after_path", "&receipt.after_path")
    start = source.index("                if checks.omitted_cut_chords")
    end = source.index("                prepared.append(", start)
    source = source[:start] + source[end:]
    return replace_once(
        source,
        '''                "planning_ms": planning_ms, "link_ms": link_ms,
                "omitted_cut_chords": checks.omitted_cut_chords,
                "omitted_entry_chords": checks.omitted_entry_chords,
                "exterior_approach": exterior_approach,''',
        '''                "planning_ms": receipt.plan_wall_ms, "link_ms": receipt.link_wall_ms,''',
    )


def build(repo, scratch, app_ref, vendor, jobs):
    here = Path(__file__).resolve().parent
    scratch.mkdir(parents=True)
    app = scratch / "app"
    archive(repo, app_ref, app)
    (app / "cam" / "vendor").symlink_to(vendor, target_is_directory=True)
    spike_tree = scratch / "spike"
    spike = spike_tree / SPIKE_PATH
    archive(
        repo, SPIKE_REF, spike_tree, (SPIKE_PATH,),
        {
            f"{SPIKE_PATH}/src/main.rs": main_source,
            f"{SPIKE_PATH}/src/native.rs": native_source,
            f"{SPIKE_PATH}/src/plan/mod.rs": lambda source: replace_once(
                source, "mod motion;", "pub(crate) mod motion;"
            ),
            f"{SPIKE_PATH}/src/plan/motion.rs": lambda source: source
            + '\n#[path = "s6_link.rs"]\npub(crate) mod s6;\n',
            f"{SPIKE_PATH}/Cargo.toml": lambda source: re.sub(
                r'path = "../../../crates/', f'path = "{app}/crates/', source
            ),
            f"{SPIKE_PATH}/Cargo.lock": lambda _: (app / "Cargo.lock").read_text(),
        },
    )
    for local, upstream in [
        ("s5_link.rs", "plan/s6_link.rs"),
        ("s5_bay_link.rs", "plan/s5_bay_link.rs"),
        ("s5_native.rs", "native/s6_replay.rs"),
    ]:
        (spike / "src" / upstream).write_bytes((here / local).read_bytes())
    env = {**os.environ, "CARGO_TARGET_DIR": str(scratch / "target"), "CARGO_BUILD_JOBS": str(jobs)}
    subprocess.run(
        ["cargo", "metadata", "--offline", "--filter-platform", "x86_64-unknown-linux-gnu",
         "--format-version", "1", "--features", "prepared-native"],
        cwd=spike, env=env, check=True, stdout=subprocess.DEVNULL,
    )
    subprocess.run(
        ["cargo", "build", "--release", "--offline", "--locked", "-j", str(jobs),
         "--features", "prepared-native"],
        cwd=spike, env=env, check=True,
    )
    print(scratch / "target/release/s5")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repo", type=Path)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("vendor", type=Path)
    parser.add_argument("--app-ref", default=APP_REF)
    parser.add_argument("--jobs", type=int, choices=range(1, 9), default=4)
    args = parser.parse_args()
    build(args.repo.resolve(), args.scratch.resolve(), args.app_ref,
          args.vendor.resolve(strict=True), args.jobs)


if __name__ == "__main__":
    main()
