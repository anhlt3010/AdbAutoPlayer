"""Copy the adb binaries of the Python bot into ``tb-adb/bin/``.

These files are not committed to git. ``tb-adb`` starts this adb server
(``adb.exe -P <port> start-server``) when nothing answers on the adb port; it looks
for it in its configured bin directory (by default ``tatabot/tb-adb/bin/``), never in
the current working directory. Copied from
``src-tauri/src-python/adb_auto_player/binaries/`` (the ``tesseract`` folder is
not needed):

- ``adb.exe``
- ``AdbWinApi.dll``
- ``AdbWinUsbApi.dll``

Run from the repo root (any Python 3, only the standard library is used)::

    python tatabot/scripts/fetch_adb.py
"""

import shutil
import sys
from pathlib import Path

TATABOT = Path(__file__).resolve().parents[1]
REPO = TATABOT.parent
SOURCE = REPO / "src-tauri" / "src-python" / "adb_auto_player" / "binaries"
DEST = TATABOT / "tb-adb" / "bin"
FILES = ("adb.exe", "AdbWinApi.dll", "AdbWinUsbApi.dll")


def main() -> int:
    """Copy every adb file that exists in the Python bot's binaries folder.

    Returns:
        0 when every file is in place, 1 otherwise.
    """
    DEST.mkdir(parents=True, exist_ok=True)
    missing: list[str] = []
    for name in FILES:
        source = SOURCE / name
        if not source.is_file():
            missing.append(str(source))
            continue
        target = DEST / name
        shutil.copyfile(source, target)
        print(f"copied {source} -> {target} ({target.stat().st_size} bytes)")
    if missing:
        print("Not found (install the Android platform-tools and copy them by hand):")
        print("\n".join(f"  {path}" for path in missing))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
