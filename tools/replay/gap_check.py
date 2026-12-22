#!/usr/bin/env python3
"""Detect missing monotonic event sequence values in a decoded stream."""
import argparse, json

def find_gaps(events):
    values = sorted(int(e["seq"]) for e in events if e.get("seq") is not None)
    return [n for left, right in zip(values, values[1:]) for n in range(left + 1, right)]

def main():
    parser = argparse.ArgumentParser(); parser.add_argument("fixture")
    events = json.load(open(parser.parse_args().fixture))
    gaps = find_gaps(events)
    if gaps: raise SystemExit("missing event sequences: " + ", ".join(map(str, gaps)))
    print("event sequence has no gaps")

if __name__ == "__main__": main()
