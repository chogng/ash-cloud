#!/usr/bin/env python3
"""Keep existing release automation working after the move to deploy/."""
from pathlib import Path
import runpy

runpy.run_path(str(Path(__file__).resolve().parents[1] / "deploy/package.py"), run_name="__main__")
