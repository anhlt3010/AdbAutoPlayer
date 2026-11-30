"""Tests that the auto rally is wired into the Clash of Critters game."""

from unittest.mock import MagicMock

from adb_auto_player.games.clash_of_critters import main  # noqa: F401  (registers)
from adb_auto_player.games.clash_of_critters.main import ClashOfCritters
from adb_auto_player.games.clash_of_critters.rally import RallyMixin
from adb_auto_player.registries import COMMAND_REGISTRY

MODULE = "clash_of_critters"


def test_auto_rally_is_registered_in_the_events_category() -> None:
    command = COMMAND_REGISTRY[MODULE][f"{MODULE}.auto_rally"]
    assert command.menu_item is not None
    assert command.menu_item.label == "Tự động tham gia Tổng Tấn Công"
    assert command.menu_item.category == "Events"


def test_the_game_has_the_rally_mixin() -> None:
    assert issubclass(ClashOfCritters, RallyMixin)


def test_the_game_supplies_what_the_mixin_only_declares() -> None:
    assert ClashOfCritters._tap_common_button is not RallyMixin._tap_common_button
    assert ClashOfCritters._open_pinball_screen is not RallyMixin._open_pinball_screen


def test_command_opens_the_eyes_then_runs_the_loop() -> None:
    # The loop itself opens the pinball screen (after closing a hunt map left open).
    game = object.__new__(ClashOfCritters)
    calls = MagicMock()
    game.open_eyes = calls.open_eyes
    game._auto_rally = calls.auto_rally
    game.auto_rally()
    assert [call[0] for call in calls.mock_calls] == ["open_eyes", "auto_rally"]
    calls.open_eyes.assert_called_once_with(device_streaming=False)
