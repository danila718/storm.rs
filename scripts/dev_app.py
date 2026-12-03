"""Wrap an existing debug build in a local macOS app for native UI inspection."""

from pathlib import Path
import plistlib
import shutil
import tempfile

root = Path(__file__).resolve().parents[1]
binary = root / "target/debug/storm"
if not binary.is_file():
    raise SystemExit("Build the app first: cargo build --locked -p storm-app")
bundle = root / ".local/Storm.app"
contents = bundle / "Contents"
executable = contents / "MacOS/storm"
executable.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=executable.parent) as temp:
    replacement = Path(temp) / "storm"
    shutil.copy2(binary, replacement)
    replacement.replace(executable)
with (contents / "Info.plist").open("wb") as file:
    plistlib.dump({
        "CFBundleIdentifier": "dev.storm.ide",
        "CFBundleName": "Storm",
        "CFBundleDisplayName": "storm.rs",
        "CFBundleExecutable": "storm",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "0.1.0",
        "CFBundleVersion": "1",
        "LSMinimumSystemVersion": "15.0",
        "NSHighResolutionCapable": True,
        "LSEnvironment": {
            "STORM_DATA_DIR": str(root / ".local/dev-data"),
            **({"STORM_LARAVEL_LSP": str(root / ".local/tools/laravel-lsp.phar")} if (root / ".local/tools/laravel-lsp.phar").is_file() else {}),
            **({"STORM_PHPACTOR": str(root / ".local/tools/phpactor.phar")} if (root / ".local/tools/phpactor.phar").is_file() else {}),
            **({"STORM_PHP": "/opt/homebrew/opt/php@8.5/bin/php"} if Path("/opt/homebrew/opt/php@8.5/bin/php").is_file() else {}),
        },
    }, file)
print(bundle)
