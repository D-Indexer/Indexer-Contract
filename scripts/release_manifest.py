#!/usr/bin/env python3
"""Build a reproducible release manifest with sha256 assets."""
import hashlib, json, pathlib, subprocess, sys

def main():
    out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "release-manifest.json")
    assets = []
    for name in sys.argv[2:]:
        path = pathlib.Path(name); digest = hashlib.sha256(path.read_bytes()).hexdigest()
        assets.append({"name": path.name, "sha256": digest})
    out.write_text(json.dumps({"source_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(), "assets": assets}, indent=2) + "\n")

if __name__ == "__main__": main()
