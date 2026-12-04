"""Check the local dependency direction defined by ADR-0001."""

import json
import subprocess
import sys


metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1",
     "--filter-platform", "aarch64-apple-darwin"], text=True
))
packages = {package["id"]: package for package in metadata["packages"]}
graph = {node["id"]: node["dependencies"] for node in metadata["resolve"]["nodes"]}
allowed = {
    "storm-app": {"storm-core", "storm-platform", "storm-project", "storm-editor", "storm-lsp", "storm-terminal", "storm-git", "storm-updater"},
    "storm-core": set(),
    "storm-updater": set(),
    "storm-platform": {"storm-core"},
    "storm-project": {"storm-core", "storm-platform"},
    "storm-editor": {"storm-core"},
    "storm-lsp": {"storm-core", "storm-platform"},
    "storm-terminal": {"storm-core", "storm-platform"},
    "storm-git": {"storm-core", "storm-platform"},
}
errors = []
for package_id in metadata["workspace_members"]:
    package = packages[package_id]
    name = package["name"]
    for dependency in graph[package_id]:
        dependency_name = packages[dependency]["name"]
        if dependency_name.startswith("storm-") and dependency_name not in allowed[name]:
            errors.append(f"Forbidden crate dependency: {name} -> {dependency_name}")
    if name in {"storm-app", "storm-editor"}:
        continue
    pending = list(graph[package_id])
    visited = set()
    while pending:
        dependency = pending.pop()
        if dependency in visited:
            continue
        visited.add(dependency)
        if packages[dependency]["name"].startswith("gpui"):
            errors.append(f"Service {name} depends on GPUI: {packages[dependency]['name']}")
        pending.extend(graph[dependency])

if errors:
    print("\n".join(errors), file=sys.stderr)
    sys.exit(1)
print(f"Architecture boundaries verified for {len(metadata['workspace_members'])} crates")
