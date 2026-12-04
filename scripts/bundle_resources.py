"""Resources shared by development and distributable macOS bundles."""
from pathlib import Path
import json
import runpy
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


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
    """Atomic per-file replacement keeps already running executable mappings intact."""
    for source in sorted(staged.rglob("*")):
        target = destination / source.relative_to(staged)
        if source.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            source.replace(target)
