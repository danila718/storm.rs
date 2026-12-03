"""Install the pinned official Phpactor PHAR into the ignored project tools directory."""
from pathlib import Path
import hashlib
import os
import tempfile
import urllib.request

VERSION = "2026.11.22.0"
SHA256 = "1ae84e18348754a94ad28b14d3ec341aded0d2c082be61e155bc33fc42690659"
root = Path(__file__).resolve().parents[1]
target = root / ".local/tools/phpactor.phar"
if target.is_file() and hashlib.sha256(target.read_bytes()).hexdigest() == SHA256:
    print(f"Phpactor {VERSION} is installed: {target}")
else:
    url = f"https://github.com/phpactor/phpactor/releases/download/{VERSION}/phpactor.phar"
    with urllib.request.urlopen(url, timeout=60) as response:
        data = response.read(32 * 1024 * 1024)
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("Phpactor checksum mismatch; existing installation was preserved")
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as file:
        temporary = Path(file.name)
        try:
            file.write(data)
            file.flush()
            os.fsync(file.fileno())
            temporary.replace(target)
        finally:
            temporary.unlink(missing_ok=True)
    print(f"Installed Phpactor {VERSION}: {target}")
