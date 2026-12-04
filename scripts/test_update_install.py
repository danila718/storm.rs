"""Exercise the real Sparkle framework/installer against disposable signed apps.

Uses loopback HTTP only in a separately compiled native harness. Production Rust
builds never enable that compile-time switch. Does not read the production key.
"""
import base64
import http.server
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import threading
import time
import uuid
from install_sparkle import ROOT, extract
from sparkle_bundle import sign
from package_update import NS
import xml.etree.ElementTree as ET


def run(*args, **kwargs):
    return subprocess.run(list(map(str, args)), check=True, **kwargs)


def main():
    with tempfile.TemporaryDirectory(prefix="storm-updater-test-") as temp:
        root = Path(temp)
        tools = root / "sparkle"
        tools.mkdir()
        extract(tools)
        private = root / "key"
        private.write_bytes(base64.b64encode(os.urandom(32)))
        private.chmod(0o600)
        # CryptoKit derives the public key for a throwaway seed, without Keychain.
        derive = root / "key.swift"
        derive.write_text('import Foundation\nimport CryptoKit\nlet seed = Data(base64Encoded: try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8))!\nprint(try Curve25519.Signing.PrivateKey(rawRepresentation: seed).publicKey.rawRepresentation.base64EncodedString())\n')
        public = subprocess.check_output(["swift", str(derive), str(private)], text=True).strip()
        binary = root / "harness"
        run("clang", "-fobjc-arc", "-fblocks", "-DSTORM_UPDATER_TEST=1", "-I", ROOT / "crates/storm-updater/native",
            ROOT / "crates/storm-updater/native/acceptance.m", "-framework", "AppKit", "-framework", "Foundation", "-o", binary)
        web = root / "web"
        web.mkdir()
        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(web), **kwargs)
            def log_message(self, *_):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}"
        try:
            for scenario in ("invalid", "current", "install"):
                report = root / f"{scenario}.log"
                report.touch()
                identifier = f"dev.storm.updater-test.{uuid.uuid4().hex}"
                bundles = []
                for version in ("1", "2"):
                    bundle = root / f"{scenario} {version}" / "Storm Update Test.app"
                    contents = bundle / "Contents"
                    (contents / "MacOS").mkdir(parents=True)
                    shutil.copy2(binary, contents / "MacOS/harness")
                    shutil.copytree(tools / "Sparkle.framework", contents / "Frameworks/Sparkle.framework", symlinks=True)
                    (contents / "Info.plist").write_bytes(plistlib.dumps({
                        "CFBundleIdentifier": identifier, "CFBundleName": "Storm Update Test",
                        "CFBundleExecutable": "harness", "CFBundlePackageType": "APPL",
                        "CFBundleVersion": version, "CFBundleShortVersionString": f"0.0.{version}",
                        "LSMinimumSystemVersion": "15.0", "LSUIElement": True,
                        "SUPublicEDKey": public, "SUFeedURL": f"{url}/feed.xml", "StormPreviewFeedURL": f"{url}/feed.xml",
                        "SUEnableAutomaticChecks": False, "SUAutomaticallyUpdate": False,
                        "SUAllowsAutomaticUpdates": False, "SUVerifyUpdateBeforeExtraction": True,
                        "SURequireSignedFeed": True, "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True},
                        "StormTestReport": str(report), "StormTestScenario": scenario,
                    }))
                    sign(bundle)
                    bundles.append(bundle)
                archive = web / "update.zip"
                run("ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", bundles[1], archive)
                signer = tools / "bin/sign_update"
                credentials = ["--ed-key-file", private]
                signature = subprocess.check_output(list(map(str, [signer, *credentials, "-p", archive])), text=True).strip()
                if scenario == "invalid":
                    signature = base64.b64encode(bytes(64)).decode()
                rss = ET.Element("rss", version="2.0")
                item = ET.SubElement(ET.SubElement(rss, "channel"), "item")
                ET.SubElement(item, "title").text = "Disposable test"
                ET.SubElement(item, f"{{{NS}}}version").text = "1" if scenario == "current" else "2"
                ET.SubElement(item, f"{{{NS}}}shortVersionString").text = "0.0.2"
                ET.SubElement(item, f"{{{NS}}}minimumSystemVersion").text = "15.0"
                ET.SubElement(item, "enclosure", {"url": f"{url}/update.zip", "length": str(archive.stat().st_size), "type": "application/octet-stream", f"{{{NS}}}edSignature": signature})
                feed = web / "feed.xml"
                feed.write_bytes(ET.tostring(rss))
                run(signer, *credentials, feed)
                with (root / "process.log").open("w") as log:
                    proc = subprocess.Popen([str(bundles[0] / "Contents/MacOS/harness")], stdout=log, stderr=log)
                    try:
                        deadline = time.monotonic() + 120
                        while time.monotonic() < deadline:
                            text = report.read_text()
                            if scenario == "install" and "relaunch:passed" in text:
                                break
                            if scenario != "install" and proc.poll() is not None:
                                if proc.returncode != 0:
                                    raise RuntimeError(text + (root / "process.log").read_text())
                                break
                            if scenario == "install" and proc.poll() not in (None, 0):
                                raise RuntimeError(text + (root / "process.log").read_text())
                            time.sleep(0.1)
                        else:
                            raise RuntimeError("Timed out: " + text + (root / "process.log").read_text())
                    finally:
                        if proc.poll() is None:
                            proc.terminate()
                        proc.wait(timeout=10)
                installed = plistlib.loads((bundles[0] / "Contents/Info.plist").read_bytes())["CFBundleVersion"]
                assert installed == ("2" if scenario == "install" else "1"), text
                if scenario == "install":
                    assert text.index("checkpoint:acknowledged") < text.index("started:2"), text
                print(f"Sparkle acceptance {scenario}: passed", flush=True)
        finally:
            server.shutdown()


if __name__ == "__main__":
    main()
