"""Tests for `warm_up_adb`.

Regression test for: the first launch after a (re)install waited 8-22 s before the
game was detected, because the installer kills the app's ADB server and the first
profile state poll had to start it and reconnect the emulator while the UI showed
nothing. `warm_up_adb` resolves the device of every profile up front so the
per-profile cache is already filled when the first poll arrives.
"""

from pathlib import Path

import pytest
from adb_auto_player.device.adb.adb_client import AdbClientHelper
from adb_auto_player.device.adb.adb_warmup import warm_up_adb
from adb_auto_player.file_loader import SettingsLoader
from adb_auto_player.tauri_context import TauriContext


@pytest.fixture
def resolved(monkeypatch: pytest.MonkeyPatch) -> list[tuple[int | None, Path]]:
    """Record (profile index, config dir) of every resolve_adb_device call."""
    calls: list[tuple[int | None, Path]] = []

    def fake_resolve() -> None:
        calls.append(
            (TauriContext.get_profile_index(), SettingsLoader.get_app_config_dir())
        )

    monkeypatch.setattr(AdbClientHelper, "resolve_adb_device", fake_resolve)
    yield calls
    TauriContext.set_profile_index(None)


def test_warms_every_numbered_profile_dir(
    tmp_path: Path, resolved: list[tuple[int | None, Path]]
) -> None:
    (tmp_path / "0").mkdir()
    (tmp_path / "1").mkdir()
    (tmp_path / "logs").mkdir()
    (tmp_path / "App.toml").write_text("")

    warm_up_adb(tmp_path, tmp_path)

    assert resolved == [(0, tmp_path / "0"), (1, tmp_path / "1")]


def test_defaults_to_profile_zero_when_config_dir_is_empty(
    tmp_path: Path, resolved: list[tuple[int | None, Path]]
) -> None:
    warm_up_adb(tmp_path, tmp_path)

    assert resolved == [(0, tmp_path / "0")]


def test_defaults_to_profile_zero_when_config_dir_is_missing(
    tmp_path: Path, resolved: list[tuple[int | None, Path]]
) -> None:
    missing = tmp_path / "does-not-exist"

    warm_up_adb(missing, tmp_path)

    assert resolved == [(0, missing / "0")]


def test_failing_profile_does_not_stop_the_others(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "0").mkdir()
    (tmp_path / "1").mkdir()
    seen: list[int | None] = []

    def fake_resolve() -> None:
        index = TauriContext.get_profile_index()
        seen.append(index)
        if index == 0:
            raise RuntimeError("device not found")

    monkeypatch.setattr(AdbClientHelper, "resolve_adb_device", fake_resolve)

    try:
        warm_up_adb(tmp_path, tmp_path)
    finally:
        TauriContext.set_profile_index(None)

    assert seen == [0, 1]
