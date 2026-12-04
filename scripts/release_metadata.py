"""Fail before building if a release tag, version or build is inconsistent."""
import os
import json
from pathlib import Path
import re
import subprocess
import urllib.error
import urllib.request
import xml.etree.ElementTree as ET
from package_update import NS
from install_sparkle import ROOT


def main():
    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT, text=True))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "storm-app")
    build = metadata["metadata"]["storm"]["build"]
    tag = os.environ["RELEASE_TAG"]
    if tag != f"v{version}" or type(build) is not int or build < 1:
        raise ValueError("Release tag/version/build mismatch")
    if subprocess.check_output(["git", "rev-list", "-n", "1", f"refs/tags/{tag}"], text=True).strip() != subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip():
        raise ValueError("Release must be built from its exact version tag")
    if os.environ["RELEASE_CHANNEL"] == "stable" and "-" in version:
        raise ValueError("Prerelease version cannot be promoted to stable")
    # Build numbers are global across both channels: never reuse/downgrade one.
    for channel in ("stable", "preview"):
        url = f"https://raw.githubusercontent.com/danila718/storm.rs/updates/{channel}.xml"
        try:
            with urllib.request.urlopen(url, timeout=30) as response:
                feed = ET.fromstring(response.read())
        except urllib.error.HTTPError as error:
            if error.code == 404:
                continue  # First publication of this channel.
            raise
        previous = [int(item.text) for item in feed.findall(f"channel/item/{{{NS}}}version")]
        if previous and build <= max(previous):
            raise ValueError(f"Build {build} does not advance the {channel} feed")
    changelog = (ROOT / "CHANGELOG.md").read_text()
    match = re.search(rf"^## {re.escape(version)}(?: —[^\n]*)?\n(.*?)(?=^## |\Z)", changelog, re.M | re.S)
    if not match:
        raise ValueError("Add this version to CHANGELOG.md before releasing")
    path = ROOT / ".local/release-notes.txt"
    path.parent.mkdir(exist_ok=True)
    path.write_text(match[1].strip() + "\n")


if __name__ == "__main__":
    main()
