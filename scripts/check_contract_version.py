#!/usr/bin/env python3
"""Fail when tracked public artifacts change without a CONTRACT_VERSION bump."""
import subprocess, sys

def main():
    base = sys.argv[1] if len(sys.argv) > 1 else "HEAD~1"
    changed = subprocess.check_output(["git", "diff", "--name-only", base, "HEAD"], text=True).splitlines()
    watched = ("events.schema.json", "errors.lock.json", "src/storage.rs", "interface.json")
    if any(path.endswith(watched) for path in changed):
        diff = subprocess.check_output(["git", "diff", base, "HEAD", "--", "src/constants.rs"], text=True)
        if "CONTRACT_VERSION" not in diff:
            raise SystemExit("public contract artifacts changed without CONTRACT_VERSION bump")

if __name__ == "__main__": main()
