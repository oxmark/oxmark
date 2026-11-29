#!/usr/bin/env python3
"""Check whether Cargo can resolve production dependencies from a registry."""

import json
import sys


def unpublished_dependencies(metadata):
    return [
        dependency["name"]
        for package in metadata["packages"]
        for dependency in package["dependencies"]
        if dependency["kind"] != "dev"
        and not (dependency["source"] or "").startswith("registry+")
        and dependency["req"] == "*"
    ]


if __name__ == "__main__":
    unpublished = unpublished_dependencies(json.load(sys.stdin))
    if unpublished:
        print(
            "Release deferred pending registry versions for " + ", ".join(unpublished),
            file=sys.stderr,
        )
    print("ready=false" if unpublished else "ready=true")
