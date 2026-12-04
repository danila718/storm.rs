"""Pinned official Sparkle distribution. Verify the archive on every cache hit."""
from pathlib import Path
import hashlib
import subprocess
import tempfile
import urllib.request

VERSION = "2.10.1"
SHA256 = "1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27"
ROOT = Path(__file__).resolve().parents[1]


def archive() -> Path:
    target = ROOT / f".local/tools/Sparkle-{VERSION}.tar.xz"
    if target.is_file() and hashlib.sha256(target.read_bytes()).hexdigest() == SHA256:
        return target
    url = f"https://github.com/sparkle-project/Sparkle/releases/download/{VERSION}/{target.name}"
    with urllib.request.urlopen(url, timeout=60) as response:
        data = response.read(64 * 1024 * 1024)
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise ValueError("Sparkle archive checksum mismatch")
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as file:
        temporary = Path(file.name)
        try:
            file.write(data)
            file.close()
            temporary.replace(target)
        finally:
            temporary.unlink(missing_ok=True)
    return target


def extract(destination: Path) -> None:
    # Never trust a previously extracted, mutable framework or signing utility.
    subprocess.run(["tar", "-xJf", str(archive()), "-C", str(destination)], check=True)


if __name__ == "__main__":
    print(archive())
