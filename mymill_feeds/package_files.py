"""Find the profiles and data files that ship inside the mymill_feeds package."""

from __future__ import annotations

from pathlib import Path
from typing import Any

_FOLDER = Path(__file__).parent


def package_folder() -> Any:
    """Return the same folder that importlib.resources.files("mymill_feeds") returns.

    For a package on disk that is the folder holding this file. Building the path directly spares each palette
    run from importing importlib.resources, which also loads tempfile, shutil and the compression modules. A
    package that is not on disk, such as one inside a zip, still goes through importlib.resources.
    """
    if (_FOLDER / "__init__.py").is_file():
        return _FOLDER
    from importlib import resources

    return resources.files("mymill_feeds")
