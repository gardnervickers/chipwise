"""Compatibility entry point for the shared installer."""
from pathlib import Path
import runpy
runpy.run_path(str(Path(__file__).resolve().parents[2]/"scripts/install_fusion_addins.py"), run_name="__main__")
