"""Security and packaging regressions; no signing keys or network required."""
import base64
import json
from pathlib import Path
import tempfile
import unittest
import xml.etree.ElementTree as ET
from bundle_resources import replace_contents
from package_update import NS, appcast
from sparkle_bundle import configuration


class UpdatePackagingTests(unittest.TestCase):
    def test_require_https_and_valid_public_key(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "config.json"
            data = {"public_key": base64.b64encode(bytes(32)).decode(),
                    "stable_feed": "https://example.com/stable.xml", "preview_feed": "https://example.com/preview.xml"}
            path.write_text(json.dumps(data))
            info = configuration(path)
            self.assertTrue(info["SURequireSignedFeed"])
            self.assertTrue(info["SUVerifyUpdateBeforeExtraction"])
            self.assertFalse(info["SUAllowsAutomaticUpdates"])
            for url in ("http://example.com/feed.xml", "https://secret@example.com/feed.xml", "file:///feed.xml"):
                path.write_text(json.dumps({**data, "stable_feed": url}))
                with self.assertRaises(ValueError):
                    configuration(path)
            path.write_text(json.dumps({**data, "public_key": base64.b64encode(bytes(31)).decode()}))
            with self.assertRaises(ValueError):
                configuration(path)

    def test_full_bundle_replacement_preserves_framework_links_and_removes_old_files(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            staged = root / "stage/Contents"
            dest = root / "Storm.app/Contents"
            (staged / "Frameworks/Sparkle.framework/Versions/B").mkdir(parents=True)
            framework = staged / "Frameworks/Sparkle.framework"
            (framework / "Versions/B/Sparkle").write_bytes(b"new")
            (framework / "Versions/Current").symlink_to("B")
            (framework / "Sparkle").symlink_to("Versions/Current/Sparkle")
            dest.mkdir(parents=True)
            (dest / "old").write_bytes(b"old")
            replace_contents(staged, dest)
            self.assertFalse((dest / "old").exists())
            final = dest / "Frameworks/Sparkle.framework/Sparkle"
            self.assertTrue(final.is_symlink())
            self.assertEqual(final.read_bytes(), b"new")

    def test_appcast_escapes_notes_versions_channel_and_rejects_non_https_archive(self):
        with tempfile.TemporaryDirectory() as temp:
            archive = Path(temp) / "Storm.zip"
            archive.write_bytes(b"archive")
            info = {"CFBundleVersion": "5", "CFBundleShortVersionString": "0.3.0", "LSMinimumSystemVersion": "15.0"}
            signature = base64.b64encode(bytes(64)).decode()
            notes = "Fix <PHP> & restore drafts"
            tree = ET.fromstring(appcast(info, archive, "https://example.com/v0.3.0/Storm.zip", signature, notes, "preview"))
            item = tree.find("channel/item")
            self.assertEqual(item.findtext("description"), notes)
            self.assertEqual(item.findtext(f"{{{NS}}}version"), "5")
            self.assertEqual(item.findtext(f"{{{NS}}}channel"), "preview")
            self.assertEqual(item.find("enclosure").get("length"), "7")
            with self.assertRaises(ValueError):
                appcast(info, archive, "http://example.com/Storm.zip", signature, notes, "stable")


if __name__ == "__main__":
    unittest.main()
