#!/usr/bin/env python3
"""Dev image tags on ghcr.io: naming and removal of old package versions (docs/ci.md)."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys

DEV_TAG = re.compile(r"(?P<contributor>[a-z0-9]+(?:-[a-z0-9]+)*)-dev-[0-9a-f]{7}")
BRANCH_LABEL = "dev.pyn.branch"
KEEP = 2


def contributor_of(login: str) -> str:
    name = re.sub(r"[^a-z0-9]+", "-", login.lower()).strip("-")
    if not name:
        raise ValueError("login has no usable characters")
    return name


def tag_for(login: str, sha: str) -> str:
    if not re.fullmatch(r"[0-9a-f]{40,64}", sha):
        raise ValueError("not a full commit id")
    return f"{contributor_of(login)}-dev-{sha[:7]}"


def branch_key(branch: str) -> str:
    """Hashed so that a branch name never reaches an image label or a command."""
    return hashlib.sha256(branch.encode()).hexdigest()


def tags_of(version: dict) -> list[str]:
    return version.get("metadata", {}).get("container", {}).get("tags", [])


def dev_only(version: dict) -> bool:
    """Untagged versions are excluded: a release's platform images are untagged."""
    tags = tags_of(version)
    return bool(tags) and all(DEV_TAG.fullmatch(t) for t in tags)


def plan_prune(versions: list[dict], contributor: str, current: str) -> list[dict]:
    """The contributor's versions beyond the newest KEEP; `current` always counts as one of those kept."""
    mine = [
        v for v in versions
        if dev_only(v) and all(DEV_TAG.fullmatch(t)["contributor"] == contributor for t in tags_of(v))
    ]
    mine.sort(key=lambda v: (current in tags_of(v), v["created_at"], v["id"]), reverse=True)
    return mine[KEEP:]


def plan_remove(versions: list[dict], branch: str, labels_of) -> list[dict]:
    return [v for v in versions if dev_only(v) and labels_of(v).get(BRANCH_LABEL) == branch]


def gh(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["gh", "api", *args], capture_output=True, text=True)


def versions_path(image: str) -> str:
    _, owner, package = image.split("/")
    return f"orgs/{owner}/packages/container/{package}/versions"


def list_versions(image: str) -> list[dict]:
    out = gh("--paginate", f"{versions_path(image)}?per_page=100", "--jq", ".[]")
    if out.returncode != 0:
        sys.exit(f"dev-image: cannot list versions: {out.stderr.strip()}")
    return [json.loads(line) for line in out.stdout.splitlines() if line]


def image_labels(image: str, version: dict) -> dict:
    ref = f"{image}@{version['name']}"
    out = subprocess.run(
        ["docker", "buildx", "imagetools", "inspect", ref, "--format", "{{json .Image}}"],
        capture_output=True, text=True,
    )
    if out.returncode != 0:
        sys.exit(f"dev-image: cannot inspect {ref}: {out.stderr.strip()}")
    return (json.loads(out.stdout).get("config") or {}).get("Labels") or {}


def delete(image: str, versions: list[dict]) -> None:
    for version in versions:
        out = gh("--method", "DELETE", f"{versions_path(image)}/{version['id']}")
        # A concurrent run may have removed it first.
        if out.returncode != 0 and "HTTP 404" not in out.stderr:
            sys.exit(f"dev-image: cannot delete version {version['id']}: {out.stderr.strip()}")
        print(f"removed {', '.join(tags_of(version))}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["meta", "prune", "remove-branch"])
    command = parser.parse_args().command
    env = os.environ
    if command == "meta":
        print(f"tag={tag_for(env['LOGIN'], env['SHA'])}")
        print(f"branch={branch_key(env['BRANCH'])}")
        return
    image = env["IMAGE"]
    versions = list_versions(image)
    if command == "prune":
        delete(image, plan_prune(versions, contributor_of(env["LOGIN"]), env["TAG"]))
        return
    # Only dev-only versions are inspected.
    candidates = [v for v in versions if dev_only(v)]
    delete(image, plan_remove(candidates, branch_key(env["BRANCH"]), lambda v: image_labels(image, v)))


if __name__ == "__main__":
    main()
