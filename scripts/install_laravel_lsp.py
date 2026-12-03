"""Install the pinned official Laravel LSP PHAR into the ignored project tools directory."""
from pathlib import Path
import hashlib
import os
import tempfile
import urllib.request

VERSION = "v0.0.32"
SHA256 = "86d43f017b2247f1da428891a84a7db66d1f4443a0858301fe3a0d38482c5a51"
root = Path(__file__).resolve().parents[1]
target = root / ".local/tools/laravel-lsp.phar"
if target.is_file() and hashlib.sha256(target.read_bytes()).hexdigest() == SHA256:
    print(f"Laravel LSP {VERSION} is installed: {target}")
else:
    url = f"https://github.com/laravel/lsp/releases/download/{VERSION}/laravel-lsp"
    with urllib.request.urlopen(url, timeout=60) as response:
        data = response.read(32 * 1024 * 1024)
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise SystemExit("Laravel LSP checksum mismatch; existing installation was preserved")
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
    print(f"Installed Laravel LSP {VERSION}: {target}")
