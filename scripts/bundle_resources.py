"""Resources shared by development and distributable macOS bundles."""
from pathlib import Path
import json
import runpy
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def bundle_version(binary: Path) -> tuple[str, str]:
    """Use workspace release metadata and reject a stale --no-build binary."""
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1",
    ], cwd=ROOT, text=True))
    version = next(p["version"] for p in metadata["packages"] if p["name"] == "storm-app")
    build = metadata["metadata"]["storm"]["build"]
    if type(build) is not int or build < 1:
        raise ValueError("workspace.metadata.storm.build must be a positive integer")
    actual = subprocess.check_output([str(binary), "--version"], text=True).strip()
    if actual != f"storm {version}":
        raise ValueError(f"Stale binary: {actual}; rebuild storm-app {version} before packaging")
    return version, str(build)


def install_resources(contents: Path) -> None:
    resources = contents / "Resources"
    lsp = resources / "lsp"
    lsp.mkdir(parents=True, exist_ok=True)
    manifest = {}
    for name in ("phpactor", "laravel_lsp"):
        # Installers verify the pinned SHA256 even on cache hits. Failure aborts
        # packaging: never silently ship a bundle without its default servers.
        metadata = runpy.run_path(str(ROOT / f"scripts/install_{name}.py"))
        target = lsp / metadata["target"].name
        shutil.copyfile(metadata["target"], target)
        target.chmod(0o644)
        manifest[target.name] = {"version": metadata["VERSION"], "sha256": metadata["SHA256"]}
    (lsp / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    shutil.copyfile(ROOT / "crates/storm-app/assets/lsp-notices.txt", lsp / "NOTICES.txt")

    # macOS encodings of the same original artwork, no runtime image tooling.
    source = ROOT / "crates/storm-app/assets/app-icon/storm.png"
    with tempfile.TemporaryDirectory() as temp:
        iconset = Path(temp) / "Storm.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                pixels = size * scale
                suffix = "@2x" if scale == 2 else ""
                subprocess.run(["sips", "-z", str(pixels), str(pixels), str(source), "--out",
                                str(iconset / f"icon_{size}x{size}{suffix}.png")],
                               check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["iconutil", "-c", "icns", str(iconset), "-o", str(resources / "Storm.icns")], check=True)


def replace_contents(staged: Path, destination: Path) -> None:
    """Replace the directory without dereferencing Sparkle framework symlinks.

    Running executable mappings survive rename. Roll back if the second rename fails.
    Staging and destination are on the same filesystem (both packaging callers).
    """
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        backup = Path(temp) / "Contents"
        had_previous = destination.exists()
        if had_previous:
            destination.replace(backup)
        try:
            staged.replace(destination)
        except BaseException:
            if had_previous:
                backup.replace(destination)
            raise
