"""Embed Sparkle, validate update policy, and sign nested executable code."""
import base64
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
from urllib.parse import urlparse
from install_sparkle import ROOT, extract


def configuration(path: Path) -> dict:
    config = json.loads(path.read_text())
    if len(base64.b64decode(config["public_key"], validate=True)) != 32:
        raise ValueError("Sparkle public key must be 32 bytes")
    for key in ("stable_feed", "preview_feed"):
        url = urlparse(config[key])
        if url.scheme != "https" or not url.netloc or url.username or url.password or url.fragment:
            raise ValueError(f"{key} must be an HTTPS URL without credentials or fragment")
    return {
        "SUFeedURL": config["stable_feed"],
        "StormPreviewFeedURL": config["preview_feed"],
        "SUPublicEDKey": config["public_key"],
        "SUEnableAutomaticChecks": False,
        "SUAutomaticallyUpdate": False,
        "SUAllowsAutomaticUpdates": False,
        "SUEnableSystemProfiling": False,
        "SUVerifyUpdateBeforeExtraction": True,
        "SURequireSignedFeed": True,
    }


def embed(contents: Path) -> None:
    target = contents / "Frameworks/Sparkle.framework"
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        source = Path(temp)
        extract(source)
        shutil.copytree(source / "Sparkle.framework", target, symlinks=True)
        notices = contents / "Resources/Sparkle-LICENSE.txt"
        shutil.copyfile(source / "LICENSE", notices)


def sign(bundle: Path, identity: str = "-") -> None:
    framework = bundle / "Contents/Frameworks/Sparkle.framework"
    extra = [] if identity == "-" else ["--options", "runtime", "--timestamp"]
    nested = [
        framework / "Versions/B/Autoupdate",
        framework / "Versions/B/Updater.app",
        framework / "Versions/B/XPCServices/Downloader.xpc",
        framework / "Versions/B/XPCServices/Installer.xpc",
        framework,
    ] if framework.exists() else []
    for path in [*nested, bundle]:
        subprocess.run(["codesign", "--force", "--sign", identity, *extra, str(path)], check=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(bundle)], check=True)
