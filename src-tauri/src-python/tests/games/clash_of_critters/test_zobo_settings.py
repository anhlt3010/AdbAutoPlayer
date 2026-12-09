"""Tests for the Zobo Hunt settings."""

import tomllib
from pathlib import Path

import pytest
from adb_auto_player.games.clash_of_critters.settings import (
    Settings,
    ZoboHuntSettings,
)
from pydantic import ValidationError

TOML_PATH = Path(__file__).resolve().parents[4] / "settings" / "ClashOfCritters.toml"


def test_defaults() -> None:
    settings = ZoboHuntSettings()
    assert settings.room_ready_timeout_seconds == 8
    assert settings.max_state_age_seconds == 8
    assert settings.hold_seconds == 1


@pytest.mark.parametrize(
    "kwargs",
    [
        {"room_ready_timeout_seconds": 0.5},
        {"room_ready_timeout_seconds": 61},
        {"max_state_age_seconds": 1},
        {"max_state_age_seconds": 61},
        {"hold_seconds": 0.4},
        {"hold_seconds": 5.5},
    ],
)
def test_bounds_rejected(kwargs: dict[str, float]) -> None:
    with pytest.raises(ValidationError):
        ZoboHuntSettings(**kwargs)


@pytest.mark.parametrize(
    "kwargs",
    [
        {"room_ready_timeout_seconds": 1},
        {"room_ready_timeout_seconds": 60},
        {"max_state_age_seconds": 2},
        {"max_state_age_seconds": 60},
        {"hold_seconds": 0.5},
        {"hold_seconds": 5},
    ],
)
def test_bounds_accepted(kwargs: dict[str, float]) -> None:
    ZoboHuntSettings(**kwargs)


def test_in_settings() -> None:
    assert "zobo_hunt" in Settings.model_fields
    assert Settings.model_fields["zobo_hunt"].title == "Săn Bắn Zobo"


def test_shipped_toml_loads_with_defaults() -> None:
    data = tomllib.loads(TOML_PATH.read_text(encoding="utf-8"))
    settings = Settings.model_validate(data)
    assert settings.zobo_hunt.room_ready_timeout_seconds == 8
    assert settings.zobo_hunt.max_state_age_seconds == 8
    assert settings.zobo_hunt.hold_seconds == 1
    assert "zobo_hunt" in data


def test_max_shots_default_and_bounds() -> None:
    assert ZoboHuntSettings().max_shots_per_room == 6
    for bad in (0, 1001):
        with pytest.raises(ValidationError):
            ZoboHuntSettings(max_shots_per_room=bad)
    assert ZoboHuntSettings(max_shots_per_room=1).max_shots_per_room == 1
    assert ZoboHuntSettings(max_shots_per_room=1000).max_shots_per_room == 1000
    data = tomllib.loads(TOML_PATH.read_text(encoding="utf-8"))
    assert data["zobo_hunt"]["max_shots_per_room"] == 6
    assert Settings.model_validate(data).zobo_hunt.max_shots_per_room == 6


def test_settle_settings_defaults_and_bounds() -> None:
    settings = ZoboHuntSettings()
    assert settings.unit_settle_seconds == 2.0
    assert settings.boss_wait_max_seconds == 10.0
    for bad in (0.4, 10.1):
        with pytest.raises(ValidationError):
            ZoboHuntSettings(unit_settle_seconds=bad)
    assert ZoboHuntSettings(unit_settle_seconds=9.9).unit_settle_seconds == 9.9
    for bad in (1, 31):
        with pytest.raises(ValidationError):
            ZoboHuntSettings(boss_wait_max_seconds=bad)
    data = tomllib.loads(TOML_PATH.read_text(encoding="utf-8"))
    assert data["zobo_hunt"]["unit_settle_seconds"] == 2.0
    assert data["zobo_hunt"]["boss_wait_max_seconds"] == 10.0
    loaded = Settings.model_validate(data).zobo_hunt
    assert (loaded.unit_settle_seconds, loaded.boss_wait_max_seconds) == (2.0, 10.0)


def test_wait_for_lock_end_default_and_toml() -> None:
    assert ZoboHuntSettings().wait_for_lock_end is True
    assert ZoboHuntSettings(wait_for_lock_end=False).wait_for_lock_end is False
    data = tomllib.loads(TOML_PATH.read_text(encoding="utf-8"))
    assert data["zobo_hunt"]["wait_for_lock_end"] is True
    assert Settings.model_validate(data).zobo_hunt.wait_for_lock_end is True
