"""Pin the wheel to the native calculator built from the same sources."""

from pathlib import Path
from runpy import run_path

from setuptools import setup
from setuptools.command.build_py import build_py


class BuildPy(build_py):
    def run(self):
        super().run()
        if not self.editable_mode:
            # Loading this stdlib-only file directly avoids importing runtime
            # dependencies in the isolated setuptools build environment.
            source_digest = run_path("mymill_feeds/native_backend.py")["source_digest"]
            path = Path(self.build_lib, "mymill_feeds", "_native.sha256")
            path.write_text(source_digest() + "\n", encoding="ascii")


setup(cmdclass={"build_py": BuildPy})
