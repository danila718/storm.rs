"""Build a compressed macOS disk image containing Storm.app and an Applications link."""
import argparse
import hashlib
import json
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def checked_bundle(bundle: Path) -> tuple[str, str, str]:
    contents = bundle / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != "dev.storm.ide":
        raise ValueError("Expected the distributable Storm.app bundle")
    if "LSEnvironment" in info:
        raise ValueError("Use package_macos.py: development bundles contain local environment paths")
    version = info["CFBundleShortVersionString"]
    if not re.fullmatch(r"[0-9]+(?:\.[0-9]+)*(?:[-+][A-Za-z0-9.-]+)?", version):
        raise ValueError("Invalid application version for the DMG filename")
    executable = contents / "MacOS/storm"
    arches = subprocess.check_output(["lipo", "-archs", str(executable)], text=True).split()
    if not arches or not set(arches) <= {"arm64", "x86_64"}:
        raise ValueError(f"Unsupported architectures: {arches}")
    architecture = "universal" if len(arches) > 1 else arches[0]
    resources = contents / "Resources"
    if info.get("CFBundleIconFile") != "Storm.icns" or not (resources / "Storm.icns").is_file():
        raise ValueError("The application icon is missing")
    manifest = json.loads((resources / "lsp/manifest.json").read_text())
    for name in ("phpactor.phar", "laravel-lsp.phar"):
        digest = hashlib.sha256((resources / "lsp" / name).read_bytes()).hexdigest()
        if digest != manifest[name]["sha256"]:
            raise ValueError(f"Bundled language server checksum mismatch: {name}")
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
    return version, architecture, info["LSMinimumSystemVersion"]


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--app", type=Path, help="Package an existing distributable .app")
    source.add_argument("--no-build", action="store_true", help="Repackage the existing release binary")
    parser.add_argument("--output", type=Path, help="DMG path (default: .local/dist/Storm-VERSION-ARCH.dmg)")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("DMG packaging requires macOS")
    if args.app:
        bundle = args.app.resolve()
    else:
        bundle = ROOT / ".local/dist/Storm.app"
        subprocess.run([sys.executable, str(ROOT / "scripts/package_macos.py")]
                       + (["--no-build"] if args.no_build else []), cwd=ROOT, check=True)
    version, arch, minimum = checked_bundle(bundle)
    output = (args.output or ROOT / f".local/dist/Storm-{version}-{arch}.dmg").resolve()
    if output.suffix.lower() != ".dmg":
        parser.error("--output must end in .dmg")
    if output.is_relative_to(bundle):
        parser.error("The DMG output must be outside the application bundle")
    output.parent.mkdir(parents=True, exist_ok=True)
    # Work beside the result so the final rename is atomic. Failed creation or
    # verification leaves any previously delivered DMG untouched.
    with tempfile.TemporaryDirectory(prefix="storm-dmg-", dir=output.parent) as temp:
        staging = Path(temp) / "payload"
        staging.mkdir()
        subprocess.run(["ditto", str(bundle), str(staging / "Storm.app")], check=True)
        (staging / "Applications").symlink_to("/Applications", target_is_directory=True)
        (staging / "Установка.txt").write_text(
            f"Storm {version} · macOS {minimum}+ · {arch}\n\n"
            "1. Перетащите Storm.app в папку Applications (Программы) рядом.\n"
            "2. Откройте Storm из Программ. После копирования образ можно извлечь.\n"
            "3. Откройте папку проекта и нажмите Trust project & start tools.\n\n"
            "При обновлении сначала завершите Storm. Ваши настройки и проекты\n"
            "хранятся отдельно от приложения и сохраняются при замене .app.\n\n"
            "Phpactor и Laravel LSP уже включены в приложение. PHP нужен отдельно.\n"
            "Для Git нужен Git; для Rust — toolchain, rust-analyzer и rust-src.\n\n"
            "Это локальная alpha с ad-hoc подписью. Developer ID и notarization\n"
            "для распространения через интернет пока не настроены.\n\n"
            "Install: drag Storm.app into Applications, then launch it from there.\n"
            "Quit the previous Storm version before replacing it.\n",
            encoding="utf-8",
        )
        image = Path(temp) / "Storm.dmg"
        subprocess.run(["hdiutil", "create", "-volname", f"Storm {version}",
                        "-srcfolder", str(staging), "-fs", "HFS+", "-format", "UDZO",
                        "-imagekey", "zlib-level=9", "-quiet", str(image)], check=True)
        subprocess.run(["hdiutil", "verify", "-quiet", str(image)], check=True)
        digest = hashlib.sha256(image.read_bytes()).hexdigest()
        checksum = Path(temp) / "Storm.dmg.sha256"
        checksum.write_text(f"{digest}  {output.name}\n", encoding="utf-8")
        image.replace(output)
        checksum.replace(output.with_suffix(".dmg.sha256"))
    print(output)
    print(f"SHA-256: {digest}")


if __name__ == "__main__":
    main()
