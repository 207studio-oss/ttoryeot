import json
import os
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path, PurePosixPath

from workspace import ENGINE, SHARED

CLI = "ttoryeot-cli"
MCP = "ttoryeot-mcp"
FFI = "ttoryeot-ffi"
CAPI = "ttoryeot-capi"
SERVER = "ttoryeot-server"
TOSS = "ttoryeot-toss"
LINUX = "x86_64-unknown-linux-gnu"


@dataclass(frozen=True)
class Crate:
    directory: str
    dependencies: frozenset[str]
    doctest: bool


def workspace():
    data = json.loads(subprocess.check_output([
        "hstn", "cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
    ]))
    return {
        p["name"]: Crate(
            Path(p["manifest_path"]).parent.relative_to(data["workspace_root"]).as_posix(),
            frozenset(d["name"] for d in p["dependencies"] if d.get("path")),
            any(t["doctest"] for t in p["targets"]),
        )
        for p in data["packages"]
    }


def changed_paths():
    if os.environ.get("GITHUB_EVENT_NAME") != "push":
        return []
    repo = os.environ["GITHUB_REPOSITORY"]
    endpoint = f"repos/{repo}/actions/workflows/ci.yml/runs?branch=main&event=push&status=success"
    try:
        base = subprocess.check_output([
            "gh", "api", endpoint, "--jq", ".workflow_runs[0].head_sha // empty",
        ], text=True).strip()
        head = os.environ["GITHUB_SHA"]
        if len(base) != len(head) or not re.fullmatch("[0-9a-f]+", base) or base == head:
            return []
        subprocess.run(["git", "merge-base", "--is-ancestor", base, head], check=True)
        diff = subprocess.check_output([
            "git", "diff", "--no-renames", "--name-only", "-z", base, head, "--",
        ])
        print(f"Last successful main push: {base}")
        return diff.decode().split("\0")[:-1]
    except (OSError, subprocess.CalledProcessError, UnicodeError) as error:
        print(f"Cannot determine changes, running full CI: {error}")
        return []


def suites(crates):
    return set(crates) - {"ttoryeot-desktop", "ttoryeot-desktop-core"}


def affected(crates, paths):
    available = suites(crates)
    owners = {crates[name].directory: name for name in available - SHARED}
    selected = set()
    for path in map(PurePosixPath, paths):
        if (
            not path.parent.parts
            or path.parts[0] not in owners
            or path.name == "Cargo.toml"
            or path.is_relative_to("hwp-core/tests")
        ):
            return available
        selected.add(owners[path.parts[0]])
    if not selected:
        return available
    pending = list(selected)
    while pending:
        dependency = pending.pop()
        for name in available - selected:
            if dependency in crates[name].dependencies:
                selected.add(name)
                pending.append(name)
    return selected


def scope(crates, paths, platform):
    selected = affected(crates, paths)
    if platform == "Windows":
        selected = selected - {TOSS}
    return {
        "CI_PACKAGES": " ".join(sorted(selected)),
        "CI_SDK": bool(selected & {CAPI, SERVER}) and platform != "Windows",
        "CI_WEB": TOSS in crates and bool(selected & {TOSS, CLI}) and platform != "Windows",
        "CI_IOS": FFI in selected and platform == "macOS",
    }


def cargo(*args):
    command = ["hstn", "cargo", *args]
    print(" ".join(command), flush=True)
    subprocess.run(command, check=True)


def package_args(packages):
    return [arg for name in sorted(packages) for arg in ("-p", name)]


def run(stage, selected, platform):
    if stage == "release":
        for name in (CLI, MCP):
            if name in selected or (name == CLI and TOSS in selected):
                cargo("build", "--release", "--locked", "-p", name)
        return
    if stage == "check" and selected:
        cargo("fmt", *package_args(selected), "--check")
    nextest = stage == "test" and shutil.which("cargo-nextest")
    crates = workspace() if nextest else {}
    groups = [selected & ENGINE] + [{name} for name in sorted(selected - ENGINE)]
    for group in filter(bool, groups):
        args = [*package_args(group), "--locked"]
        if stage == "check":
            cargo("clippy", *args, "--all-targets", "--", "-D", "warnings")
            if platform == "macOS":
                cargo("clippy", *args, "--all-targets", "--target", LINUX, "--", "-D", "warnings")
        elif stage == "test":
            if nextest:
                cargo("nextest", "run", *args)
                if any(crates[name].doctest for name in group):
                    cargo("test", "--doc", *args)
            else:
                cargo("test", *args)
        else:
            raise ValueError(stage)


def main(stage):
    platform = os.environ["RUNNER_OS"]
    if stage == "scope":
        plan = scope(workspace(), changed_paths(), platform)
        print(f"{platform} packages: {plan['CI_PACKAGES'] or '(none)'}")
        with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
            for key, value in plan.items():
                print(f"{key}={str(value).lower() if isinstance(value, bool) else value}", file=env)
    else:
        run(stage, set(os.environ["CI_PACKAGES"].split()), platform)


if __name__ == "__main__":
    main(sys.argv[1])
