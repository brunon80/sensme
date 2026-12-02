#!/usr/bin/env python3
"""Phase 15 baseline verification (read-only).

Verifies the frozen Phase-14 release baseline in
/home/bruno/projects/decomps/sensme_channels against release/release_manifest.json
and reports the main application git state. Writes nothing.
"""
import hashlib
import json
import subprocess
import sys

FROZEN = "/home/bruno/projects/decomps/sensme_channels"
APP = "/home/bruno/projects/sensme"

def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def main() -> int:
    manifest = json.load(open(f"{FROZEN}/release/release_manifest.json"))
    expected = {}
    expected.update(manifest["source_hashes"])
    expected.update(manifest["test_hashes"])
    expected.update(manifest["deliverable_hashes"])
    # container files self-update during the release finalize pass
    # (release_integrity.json -> deliverable_hashes_note); excluded.
    containers = {
        "release/release_manifest.json",
        "release/release_integrity.json",
    }

    results, failures = {}, []
    for rel, want in sorted(expected.items()):
        if rel in containers:
            continue
        got = sha256(f"{FROZEN}/{rel}")
        results[rel] = {"expected": want, "actual": got, "match": got == want}
        if got != want:
            failures.append(rel)

    git = subprocess.run(
        ["git", "-C", APP, "status", "--porcelain"], capture_output=True, text=True
    ).stdout.strip().splitlines()
    modified_tracked = [l for l in git if not l.startswith("??")]

    head = subprocess.run(
        ["git", "-C", APP, "rev-parse", "--short", "HEAD"], capture_output=True, text=True
    ).stdout.strip()

    report = {
        "release_id": manifest["release_id"],
        "frozen_repo": FROZEN,
        "files_checked": len(results),
        "files_matched": sum(1 for r in results.values() if r["match"]),
        "failures": failures,
        "container_files_excluded": sorted(containers),
        "app_head": head,
        "app_modified_tracked_files": modified_tracked,
        "verdict": "PASS" if not failures and not modified_tracked else "FAIL",
    }
    print(json.dumps(report, indent=1))
    return 0 if report["verdict"] == "PASS" else 1

if __name__ == "__main__":
    sys.exit(main())
