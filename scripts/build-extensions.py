#!/usr/bin/env python3
"""Assembles dist-extensions/<browser>/ and a zip of each from the shared code."""
import shutil
from pathlib import Path

root = Path(__file__).resolve().parent.parent
out = root / "dist-extensions"
shutil.rmtree(out, ignore_errors=True)
for browser in ("chrome", "edge", "firefox"):
    target = out / browser
    shutil.copytree(root / "extensions" / "shared", target)
    shutil.copy(root / "extensions" / browser / "manifest.json", target)
    shutil.make_archive(str(out / f"download-manager-{browser}"), "zip", target)
    print(target)
