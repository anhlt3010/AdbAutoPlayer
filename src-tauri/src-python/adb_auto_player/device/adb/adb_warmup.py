"""Warm up the ADB connection while the app window is still loading."""

import logging
from pathlib import Path

from adb_auto_player.file_loader import SettingsLoader
from adb_auto_player.tauri_context import TauriContext

from .adb_client import AdbClientHelper

_DEFAULT_PROFILE_INDEXES = [0]


def warm_up_adb(base_config_dir: Path, resource_dir: Path) -> None:
    """Start the ADB server and connect each profile's device ahead of time.

    After a fresh install the app's own ADB server is not running (the installer
    kills it), so the first profile state poll would otherwise wait for the server
    start plus the emulator reconnect. `AdbClientHelper.resolve_adb_device` is
    cached per profile, so resolving it here makes that first poll instant.

    Must run in its own thread: it sets the per-thread settings and profile
    context. Never raises; a profile that cannot be resolved is only logged.

    Args:
        base_config_dir: App config dir that holds one numbered folder per profile.
        resource_dir: App resource dir (contains the bundled `binaries`).
    """
    SettingsLoader.set_resource_dir(resource_dir)
    for profile_index in _profile_indexes(base_config_dir):
        TauriContext.set_profile_index(profile_index)
        SettingsLoader.set_app_config_dir(base_config_dir / str(profile_index))
        try:
            AdbClientHelper.resolve_adb_device()
        except Exception as e:
            logging.debug(f"ADB warm-up for profile {profile_index} failed: {e}")


def _profile_indexes(base_config_dir: Path) -> list[int]:
    try:
        indexes = sorted(
            int(entry.name)
            for entry in base_config_dir.iterdir()
            if entry.is_dir() and entry.name.isdecimal()
        )
    except OSError:
        return list(_DEFAULT_PROFILE_INDEXES)
    return indexes or list(_DEFAULT_PROFILE_INDEXES)
