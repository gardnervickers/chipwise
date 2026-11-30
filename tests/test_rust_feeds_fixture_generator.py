import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys


def test_source_hashes_follow_the_machine_profile_read(tmp_path):
    repo = Path(__file__).resolve().parents[1]
    generator = Path("scripts/generate-rust-feeds-fixtures.py")
    config = Path("tests/fixtures/mill-config")
    machines = Path("mymill_feeds/profiles/machines")
    (tmp_path / generator.parent).mkdir()
    shutil.copy2(repo / generator, tmp_path / generator)
    shutil.copytree(repo / "mymill_feeds", tmp_path / "mymill_feeds",
                    ignore=shutil.ignore_patterns("__pycache__"))
    shutil.copytree(repo / config, tmp_path / config)

    def generate(*args):
        subprocess.run([sys.executable, str(generator), *args], cwd=tmp_path, check=True)
        fixture = tmp_path / "tests/fixtures/rust-feeds/evaluate_cut.json"
        return json.loads(fixture.read_text())["oracle"]["source_sha256"]

    original = generate()
    unused = tmp_path / machines / "generic-mill.yaml"
    unused.write_bytes(unused.read_bytes() + b"\n# unrelated edit\n")
    assert generate("--check") == original

    used = config / machines / "pm728vt.yaml"
    assert str(used) in original
    edited = (tmp_path / used).read_bytes() + b"\n# loaded profile edit\n"
    (tmp_path / used).write_bytes(edited)
    assert generate() == original | {str(used): hashlib.sha256(edited).hexdigest()}
