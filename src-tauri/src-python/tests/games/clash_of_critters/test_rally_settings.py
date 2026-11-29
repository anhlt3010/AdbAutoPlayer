"""Tests for the auto rally settings."""

import pytest
from adb_auto_player.games.clash_of_critters.settings import RallySettings, Settings
from pydantic import ValidationError


def test_defaults() -> None:
    settings = RallySettings()
    assert settings.poll_seconds == 2
    assert settings.rejoin_cooldown_seconds == 60
    assert settings.screen_timeout_seconds == 15
    assert settings.idle_limit_seconds == 300
    assert settings.max_scroll_steps == 8


@pytest.mark.parametrize(
    "kwargs",
    [
        {"poll_seconds": 0},
        {"rejoin_cooldown_seconds": -1},
        {"screen_timeout_seconds": 1},
        {"idle_limit_seconds": 10},
        {"max_scroll_steps": -1},
        {"max_scroll_steps": 31},
    ],
)
def test_bounds_rejected(kwargs: dict[str, int]) -> None:
    with pytest.raises(ValidationError):
        RallySettings(**kwargs)


def test_zero_scroll_steps_is_valid() -> None:
    assert RallySettings(max_scroll_steps=0).max_scroll_steps == 0


def test_in_settings() -> None:
    assert "rally" in Settings.model_fields
