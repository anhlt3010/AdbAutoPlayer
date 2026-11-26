"""Tests for the Clone Farming command of Clash of Critters."""

from unittest.mock import MagicMock

from adb_auto_player.games.clash_of_critters import main  # noqa: F401  (registers)
from adb_auto_player.games.clash_of_critters.main import ClashOfCritters
from adb_auto_player.registries import COMMAND_REGISTRY

MODULE = "clash_of_critters"


def test_clone_farming_is_registered_in_the_clones_category() -> None:
    command = COMMAND_REGISTRY[MODULE][f"{MODULE}.clone_farming"]
    assert command.menu_item is not None
    assert command.menu_item.label == "Clone Farming"
    assert command.menu_item.category == "Clones"


def test_clone_farming_starts_the_game_first() -> None:
    bot = ClashOfCritters.__new__(ClashOfCritters)
    bot.open_eyes = MagicMock()
    bot.clone_farming()
    bot.open_eyes.assert_called_once_with(device_streaming=False)
