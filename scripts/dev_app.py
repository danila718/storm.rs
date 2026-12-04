"""Wrap an existing build in a local macOS app with the same resources as release."""
import argparse
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
from bundle_resources import bundle_version, install_resources, replace_contents

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--profile", choices=("debug", "release"), default="debug")
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
binary = root / "target" / args.profile / "storm"
if not binary.is_file():
    raise SystemExit("Build the app first: cargo build --locked -p storm-app [--release]")
version, build = bundle_version(binary)
bundle = root / ".local/Storm.app"
bundle.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=bundle.parent) as temp:
    staged = Path(temp) / "Storm.app"
    contents = staged / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    shutil.copy2(binary, contents / "MacOS/storm")
    install_resources(contents)
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": "dev.storm.ide", "CFBundleName": "Storm",
        "CFBundleDisplayName": "storm.rs", "CFBundleExecutable": "storm",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version,
        "CFBundleVersion": build, "CFBundleIconFile": "Storm.icns",
        "LSMinimumSystemVersion": "15.0", "NSHighResolutionCapable": True,
        "StormDevelopmentBundle": True,
        "LSEnvironment": {"STORM_DATA_DIR": str(root / ".local/dev-data")},
    }))
    subprocess.run(["codesign", "--force", "--sign", "-", str(staged)], check=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(staged)], check=True)
    replace_contents(contents, bundle / "Contents")
subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
print(bundle)
