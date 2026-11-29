#!/usr/bin/env python3
"""Compare two builds of the Oxmark performance benchmark on one machine."""

import argparse
import csv
import os
from pathlib import Path
from statistics import median
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def read_sample(binary, case, milliseconds):
    command = [str(binary.resolve())]
    if case:
        command.append(case)
    output = subprocess.check_output(
        command,
        text=True,
        cwd=ROOT,
        env={**os.environ, "OXMARK_BENCH_MS": str(milliseconds)},
    )
    sample = {}
    for row in csv.DictReader(output.splitlines()):
        key = (row["case"], row["phase"])
        if key in sample:
            raise ValueError(f"duplicate benchmark row: {key}")
        sample[key] = (row["documents"], row["bytes"], row["fingerprint"], float(row["ns"]))
    if not sample:
        raise ValueError(f"no benchmark rows from {binary}")
    return sample


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rounds", type=int, default=8)
    parser.add_argument("--milliseconds", type=int, default=40)
    parser.add_argument("--case", help="run only the named workload")
    parser.add_argument("--raw", type=Path, help="save every timing to this CSV")
    args = parser.parse_args()
    if args.rounds < 2 or args.milliseconds < 1:
        parser.error("use at least two rounds and positive sample duration")

    timings = {}
    raw = []
    metadata = None
    binaries = (args.baseline, args.candidate)
    for i in range(args.rounds):
        order = (0, 1) if i % 2 == 0 else (1, 0)
        pair = {}
        for side in order:
            sample = read_sample(binaries[side], args.case, args.milliseconds)
            signature = {key: row[:3] for key, row in sample.items()}
            if metadata is None:
                metadata = signature
            if signature != metadata:
                changed = [
                    key for key in metadata.keys() | signature.keys()
                    if metadata.get(key) != signature.get(key)
                ]
                raise ValueError(f"corpus or output mismatch in {binaries[side]}: {changed}")
            pair[side] = sample
        for key, (documents, size, fingerprint) in metadata.items():
            before = pair[0][key][3]
            after = pair[1][key][3]
            timings.setdefault(key, []).append((before, after))
            raw.append((i + 1, *key, documents, size, fingerprint, before, after))

    if args.raw:
        with args.raw.open("w", newline="") as file:
            writer = csv.writer(file)
            writer.writerow(
                ("round", "case", "phase", "documents", "bytes", "fingerprint", "baseline_ns", "candidate_ns")
            )
            writer.writerows(raw)

    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(
        ("case", "phase", "baseline_ns", "candidate_ns", "paired_delta_pct", "min_pct", "max_pct")
    )
    for key, samples in timings.items():
        before, after = zip(*samples)
        deltas = [(b / a - 1) * 100 for a, b in samples]
        writer.writerow(
            (*key, f"{median(before):.1f}", f"{median(after):.1f}",
             f"{median(deltas):+.1f}", f"{min(deltas):+.1f}", f"{max(deltas):+.1f}")
        )


if __name__ == "__main__":
    main()
