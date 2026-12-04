"""Create and verify the signed full-app ZIP and signed Sparkle appcast (no publishing)."""
import argparse
import base64
from datetime import datetime, timezone
from email.utils import format_datetime
import hashlib
from pathlib import Path
import plistlib
import subprocess
import tempfile
from urllib.parse import urlparse
import xml.etree.ElementTree as ET
from install_sparkle import ROOT, extract
from package_dmg import checked_bundle

NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"
ET.register_namespace("sparkle", NS)


def appcast(info: dict, archive: Path, url: str, signature: str, notes: str, channel: str) -> bytes:
    parsed = urlparse(url)
    if parsed.scheme != "https" or not parsed.netloc or parsed.username or parsed.password:
        raise ValueError("Update archive URL must be HTTPS without credentials")
    if len(base64.b64decode(signature, validate=True)) != 64:
        raise ValueError("Invalid Ed25519 signature")
    root = ET.Element("rss", version="2.0")
    feed = ET.SubElement(root, "channel")
    ET.SubElement(feed, "title").text = "Storm updates"
    item = ET.SubElement(feed, "item")
    ET.SubElement(item, "title").text = f"Storm {info['CFBundleShortVersionString']}"
    ET.SubElement(item, "pubDate").text = format_datetime(datetime.now(timezone.utc))
    ET.SubElement(item, "description", {f"{{{NS}}}format": "plain-text"}).text = notes
    for key, value in {
        "version": info["CFBundleVersion"],
        "shortVersionString": info["CFBundleShortVersionString"],
        "minimumSystemVersion": info["LSMinimumSystemVersion"],
        "hardwareRequirements": "arm64",
    }.items():
        ET.SubElement(item, f"{{{NS}}}{key}").text = value
    if channel == "preview":
        ET.SubElement(item, f"{{{NS}}}channel").text = "preview"
    elif channel != "stable":
        raise ValueError("Unknown update channel")
    ET.SubElement(item, "enclosure", {
        "url": url, "length": str(archive.stat().st_size), "type": "application/octet-stream",
        f"{{{NS}}}edSignature": signature,
    })
    ET.indent(root)
    return ET.tostring(root, encoding="utf-8", xml_declaration=True) + b"\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=ROOT / ".local/dist/Storm.app")
    parser.add_argument("--output", type=Path, default=ROOT / ".local/dist")
    parser.add_argument("--notes", type=Path, required=True)
    parser.add_argument("--channel", choices=("stable", "preview"), default="stable")
    parser.add_argument("--tag", help="Must equal v + bundle version")
    parser.add_argument("--asset-base", help="HTTPS version-specific archive directory")
    keys = parser.add_mutually_exclusive_group()
    keys.add_argument("--account", default="dev.storm.ide.sparkle", help="Sparkle Keychain account")
    keys.add_argument("--key-file", type=Path, help="CI secret file; never printed or copied")
    args = parser.parse_args()
    bundle = args.app.resolve()
    version, arch, _ = checked_bundle(bundle)
    if arch != "arm64":
        parser.error("The first update feed supports arm64 only")
    tag = args.tag or f"v{version}"
    if tag != f"v{version}":
        parser.error("Release tag does not match the bundle version")
    if args.channel == "stable" and "-" in version:
        parser.error("Prerelease versions must use the preview channel")
    info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
    if not info.get("SURequireSignedFeed") or not info.get("SUVerifyUpdateBeforeExtraction"):
        parser.error("Bundle must require signed feed and pre-extraction archive verification")
    args.output.mkdir(parents=True, exist_ok=True)
    name = f"Storm-{version}-{arch}.zip"
    base = args.asset_base or f"https://github.com/danila718/storm.rs/releases/download/{tag}"
    with tempfile.TemporaryDirectory(dir=args.output) as temp:
        temp = Path(temp)
        tools = temp / "sparkle"
        tools.mkdir()
        extract(tools)
        sign = tools / "bin/sign_update"
        credentials = ["--ed-key-file", str(args.key_file.resolve())] if args.key_file else ["--account", args.account]
        archive = temp / name
        subprocess.run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", str(bundle), str(archive)], check=True)
        # A wrong private key must fail packaging, before anything is published.
        signature = subprocess.check_output([str(sign), *credentials, "-p", str(archive)], text=True).strip()
        subprocess.run(["swift", str(ROOT / "scripts/verify_update.swift"), info["SUPublicEDKey"], str(archive), signature], check=True)
        feed = temp / f"{args.channel}.xml"
        feed.write_bytes(appcast(info, archive, f"{base}/{name}", signature, args.notes.read_text(), args.channel))
        subprocess.run([str(sign), *credentials, str(feed)], check=True)
        subprocess.run([str(sign), *credentials, "--verify", str(feed)], check=True)
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        checksum = temp / f"{name}.sha256"
        checksum.write_text(f"{digest}  {name}\n")
        for path in (archive, checksum, feed):
            path.replace(args.output / path.name)
    print(args.output / name)
    print(args.output / f"{args.channel}.xml")


if __name__ == "__main__":
    main()
