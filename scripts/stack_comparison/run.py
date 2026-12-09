#!/usr/bin/env python3
"""Compare two revisions of the Oxmark stack (oxmark, oxlight, oxmaid) on one machine.

Expects clones of the three repositories side by side under --repos. Each
revision gets detached worktrees under --work, and the driver in this
directory is built once per revision with [patch.crates-io] pointing at them.
Runs alternate between the two builds, each run reports the median of its
iterations, and the table shows the median over the rounds. The output hash
must match, so both revisions produced the same HTML or SVG.

    python3 scripts/stack_comparison/run.py --repos .. \
        --before oxmark=cb33435f,oxlight=96672d3,oxmaid=7ba9553 \
        --after oxmark=main,oxlight=main,oxmaid=main
"""

import argparse
import glob
import os
import shutil
import statistics
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
CRATES = ("oxmark", "oxlight", "oxmaid")
SMALL = "# Release notes\n\nThis version adds *emphasis*, a [link](https://example.com) and `code`.\n\n- First item\n- Second item with **bold**\n\n> A quote.\n"


def git(repo, *args):
    return subprocess.check_output(["git", "-C", str(repo), *args], text=True).strip()


def checkout(repos, work, label, refs):
    paths = {}
    for crate in CRATES:
        dest = work / f"{crate}-{label}"
        if not dest.exists():
            git(repos / crate, "worktree", "add", "--detach", str(dest), refs[crate])
        paths[crate] = dest
    return paths


def build(work, label, paths):
    crate = work / f"driver-{label}"
    crate.mkdir(exist_ok=True)
    shutil.copytree(HERE / "src", crate / "src", dirs_exist_ok=True)
    manifest = (HERE / "Cargo.toml").read_text()
    manifest += "\n[patch.crates-io]\n" + "".join(f'{c} = {{ path = "{p}" }}\n' for c, p in paths.items())
    (crate / "Cargo.toml").write_text(manifest)
    subprocess.check_call(["cargo", "build", "--quiet", "--release"], cwd=crate)
    return crate / "target" / "release" / "stack-comparison"


def inputs(work, before):
    """Builds the inputs once, from the `before` checkouts, so both builds read the same files."""
    d = work / "inputs"
    d.mkdir(exist_ok=True)
    registry = Path(os.path.expanduser("~/.cargo/registry/src"))
    readmes = sorted(str(p) for p in registry.rglob("*") if p.is_file() and p.name.lower().startswith("readme") and p.name.lower().endswith(".md"))
    (d / "readmes.md").write_bytes(b"".join(Path(p).read_bytes() for p in readmes))
    (d / "small.md").write_text(SMALL)
    tour = ["# Code tour\n"]
    for name in ("lib", "block", "inline", "html", "slug", "scan"):
        code = (before["oxmark"] / "src" / f"{name}.rs").read_text()
        tour.append(f"\nSome text about `{name}.rs`.\n\n## {name}.rs\n\n```rust\n{code}```\n")
    (d / "code.md").write_text("".join(tour))
    src = sorted(glob.glob(str(before["oxlight"] / "src" / "*.rs"))) + sorted(glob.glob(str(before["oxlight"] / "src" / "*" / "*.rs")))
    (d / "rust.rs").write_bytes(b"".join(Path(p).read_bytes() for p in src))
    langs = before["oxlight"] / "tests" / "fixtures" / "langs"
    (d / "grammars.json").write_bytes(b"".join((langs / f"{l}.json").read_bytes() for l in ("rust", "typescript", "javascript", "json")))
    return d


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repos", type=Path, required=True)
    parser.add_argument("--work", type=Path, default=Path("/tmp/oxmark-stack-comparison"))
    parser.add_argument("--before", required=True)
    parser.add_argument("--after", required=True)
    parser.add_argument("--rounds", type=int, default=5)
    args = parser.parse_args()
    repos, work = args.repos.resolve(), args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    refs = {label: dict(kv.split("=") for kv in spec.split(",")) for label, spec in (("before", args.before), ("after", args.after))}
    trees = {label: checkout(repos, work, label, refs[label]) for label in refs}
    bins = {label: build(work, label, trees[label]) for label in refs}
    d = inputs(work, trees["before"])
    env = {**os.environ, "OXLIGHT_FIXTURES": str(trees["after"]["oxlight"] / "tests" / "fixtures")}
    fixtures = trees["after"]["oxmaid"] / "tests" / "fixtures" / "svg"
    workloads = [
        ("oxmark, READMEs, Comark defaults", ["md", "20", d / "readmes.md"]),
        ("oxmark, READMEs, `Options::gfm()`", ["gfm", "20", d / "readmes.md"]),
        ("oxmark, small document ×1000", ["md", "9", d / "small.md"]),
        ("oxmark + oxlight, Markdown with Rust code, two themes", ["mdhl", "5", d / "code.md"]),
        ("oxlight, Rust, one theme", ["light", "5", "rust", d / "rust.rs"]),
        ("oxlight, Rust, two themes", ["light2", "5", "rust", d / "rust.rs"]),
        ("oxlight, JSON, one theme", ["light", "5", "json", d / "grammars.json"]),
        ("oxmaid, every SVG fixture", ["maid", "2", fixtures]),
    ]
    print("| Workload | Before | After | Change | Output |")
    print("| --- | ---: | ---: | ---: | --- |")
    for name, cmd in workloads:
        times = {"before": [], "after": []}
        hashes = {}
        for _ in range(args.rounds):
            for label in ("before", "after"):
                out = subprocess.check_output([str(bins[label]), *map(str, cmd)], text=True, env=env).split()
                times[label].append(float(out[0]))
                hashes[label] = out[1]
        b, a = statistics.median(times["before"]), statistics.median(times["after"])
        same = "identical" if hashes["before"] == hashes["after"] else "DIFFERENT"
        print(f"| {name} | {b:.2f} ms | {a:.2f} ms | {(a / b - 1) * 100:+.0f}% (×{b / a:.2f}) | {same} |", flush=True)


if __name__ == "__main__":
    main()
