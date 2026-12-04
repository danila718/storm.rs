"""CI-only publication: immutable artifacts first; update discovery last."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import urllib.request
from install_sparkle import ROOT


def run(*args, **kwargs):
    subprocess.run(list(map(str, args)), check=True, **kwargs)


def main():
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise ValueError("Publish only through the release workflow")
    tag = os.environ["RELEASE_TAG"]
    channel = os.environ["RELEASE_CHANNEL"]
    dist = ROOT / ".local/dist"
    assets = sorted(p for p in dist.iterdir() if p.suffix in (".zip", ".dmg", ".sha256"))
    if len(assets) != 4:
        raise ValueError("Expected exactly ZIP, DMG and their two checksums")
    run("gh", "release", "create", tag, "--verify-tag", "--draft", "--title", f"Storm {tag[1:]}", "--notes-file", ROOT / ".local/release-notes.txt")
    run("gh", "release", "upload", tag, *assets, dist / f"{channel}.xml")
    run("gh", "release", "edit", tag, "--draft=false", f"--prerelease={'true' if channel == 'preview' else 'false'}")
    # Unauthenticated reads test the exact path used by installed applications.
    for asset in assets:
        url = f"https://github.com/danila718/storm.rs/releases/download/{tag}/{asset.name}"
        with urllib.request.urlopen(url, timeout=120) as response:
            digest = hashlib.sha256()
            for chunk in iter(lambda: response.read(1024 * 1024), b""):
                digest.update(chunk)
            remote = digest.hexdigest()
        if remote != hashlib.sha256(asset.read_bytes()).hexdigest():
            raise ValueError(f"Published asset mismatch: {asset.name}; feed NOT promoted")
    # Serialize releases in the workflow; no force push and no mutation of version assets.
    with tempfile.TemporaryDirectory() as temp:
        checkout = Path(temp) / "feed"
        run("git", "worktree", "add", "--detach", checkout, "HEAD", cwd=ROOT)
        try:
            exists = subprocess.run(["git", "ls-remote", "--exit-code", "--heads", "origin", "updates"], cwd=ROOT, capture_output=True)
            if exists.returncode == 0:
                run("git", "fetch", "origin", "updates", cwd=checkout)
                run("git", "switch", "-C", "updates", "FETCH_HEAD", cwd=checkout)
            elif exists.returncode == 2:
                run("git", "switch", "--orphan", "updates", cwd=checkout)
            else:
                raise ValueError("Cannot inspect feed branch; refusing to publish")
            (checkout / f"{channel}.xml").write_bytes((dist / f"{channel}.xml").read_bytes())
            run("git", "add", f"{channel}.xml", cwd=checkout)
            run("git", "-c", "user.name=Storm releases", "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com", "commit", "-m", f"release: {channel} {tag}", cwd=checkout)
            run("git", "push", "origin", "HEAD:updates", cwd=checkout)
        finally:
            run("git", "worktree", "remove", "--force", checkout, cwd=ROOT)


if __name__ == "__main__":
    main()
