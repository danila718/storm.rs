"""Build a relocatable local-alpha .app, with bundled PHP language servers and app icon."""
import argparse
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile

from bundle_resources import install_resources, replace_contents

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--profile", choices=("debug", "release"), default="release")
parser.add_argument("--output", type=Path, default=Path(".local/dist/Storm.app"))
parser.add_argument("--no-build", action="store_true", help="Package an existing build")
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
bundle = args.output.resolve()
if sys.platform != "darwin":
    parser.error("The alpha bundle currently supports macOS only")
if bundle.suffix != ".app":
    parser.error("--output must end in .app")
if bundle.exists():
    info = bundle / "Contents/Info.plist"
    if not info.is_file() or plistlib.loads(info.read_bytes()).get("CFBundleIdentifier") != "dev.storm.ide":
        parser.error("Refusing to overwrite an unrelated app bundle")
if not args.no_build:
    subprocess.run(["cargo", "build", "--locked", "-p", "storm-app"] +
                   (["--release"] if args.profile == "release" else []), cwd=root, check=True)
binary = root / "target" / args.profile / "storm"
if not binary.is_file():
    parser.error(f"Build missing: {binary}")
bundle.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=bundle.parent) as temp:
    staged = Path(temp) / "Storm.app"
    contents = staged / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    shutil.copy2(binary, contents / "MacOS/storm")
    install_resources(contents)
    version = subprocess.check_output([str(binary), "--version"], text=True).strip().split()[-1]
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": "dev.storm.ide", "CFBundleName": "Storm",
        "CFBundleDisplayName": "storm.rs", "CFBundleExecutable": "storm",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version,
        "CFBundleVersion": "2", "CFBundleIconFile": "Storm.icns", "LSMinimumSystemVersion": "15.0",
        "NSHighResolutionCapable": True,
    }))
    subprocess.run(["codesign", "--force", "--sign", "-", str(staged)], check=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(staged)], check=True)
    replace_contents(contents, bundle / "Contents")
subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
print(bundle)
