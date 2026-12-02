"""Which game version the Quick Deploy was checked against, and which one is running.

The game updates its Lua scripts without a new APK (a "resource" update), so the
version that counts is the newest resource version when there is one, else the APK
version. The patcher checks the real structure of the game's function before it writes
anything, so an unlisted version is still tried; this list only decides what is said
to the user.
"""

from __future__ import annotations

import logging
import re
from dataclasses import dataclass

from .memory import DeviceMemory

# Versions on which the Quick Deploy was run and confirmed by the "Đã triển khai" counter.
VERIFIED_VERSIONS = ("0.51.1", "0.52.1", "0.53.1")

_APK_VERSION = re.compile(r"versionName=(\S+)")
_RESOURCE_CATALOG = re.compile(r"CombineLpakCatalog\.\w+?_v(\d+(?:\.\d+)*)\.(\d+)\.bin")


@dataclass(frozen=True)
class GameVersion:
    """The version of the installed game.

    Attributes:
        apk: ``versionName`` of the installed APK, if it could be read.
        resource: Version of the newest downloaded resource update, if there is one.
        build: Build number of that resource update.
    """

    apk: str | None = None
    resource: str | None = None
    build: str | None = None

    @property
    def name(self) -> str:
        """The version that counts: the newest resource update, else the APK."""
        return self.resource or self.apk or "không rõ"

    @property
    def verified(self) -> bool:
        """Whether the Quick Deploy was confirmed on this version."""
        return self.name in VERIFIED_VERSIONS

    def describe(self) -> str:
        """Return a short text such as ``0.52.1 (APK 0.51.1, bản tài nguyên 179122)``."""
        extra = []
        if self.apk and self.apk != self.name:
            extra.append(f"APK {self.apk}")
        if self.build:
            extra.append(f"bản tài nguyên {self.build}")
        return f"{self.name} ({', '.join(extra)})" if extra else self.name


def verified_text() -> str:
    """Return the verified versions as text, for messages."""
    return ", ".join(VERIFIED_VERSIONS)


def _version_key(version: str) -> tuple[int, ...]:
    return tuple(int(part) for part in version.split("."))


def parse_apk_version(dumpsys_text: str) -> str | None:
    """Read ``versionName`` from ``dumpsys package`` output."""
    match = _APK_VERSION.search(dumpsys_text)
    return match.group(1) if match else None


def parse_resource_version(listing: str) -> tuple[str, str] | None:
    """Find the newest resource update in a listing of the game's ``files`` folder.

    Args:
        listing: Output of ``ls`` on the folder (one file name per line).

    Returns:
        ``(version, build)`` of the newest ``CombineLpakCatalog`` file, or None.
    """
    found = _RESOURCE_CATALOG.findall(listing)
    if not found:
        return None
    return max(found, key=lambda item: (_version_key(item[0]), int(item[1])))


def detect_game_version(memory: DeviceMemory) -> GameVersion | None:
    """Read the version of the running game through the (root) shell.

    Args:
        memory: The attached device memory (gives the package name and the shell).

    Returns:
        The version, or None when nothing could be read. Never raises.
    """
    try:
        package = memory.package
        apk = parse_apk_version(
            memory.run_root(f"dumpsys package {package} | grep versionName")
        )
        resource = parse_resource_version(
            memory.run_root(f"ls /data/data/{package}/files")
        )
    except Exception as error:
        logging.debug(f"Quick deploy: cannot read the game version ({error!r}).")
        return None
    if apk is None and resource is None:
        return None
    return GameVersion(apk, *(resource or (None, None)))
