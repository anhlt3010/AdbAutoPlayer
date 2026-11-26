"""Tests for the Clone Farming command of Clash of Critters."""

from pathlib import Path
from unittest.mock import MagicMock

import cv2
import numpy as np
import pytest
from adb_auto_player.games.clash_of_critters import clone_farming
from adb_auto_player.games.clash_of_critters import main  # noqa: F401  (registers)
from adb_auto_player.games.clash_of_critters.auto_battle import (
    DEFEAT_TITLE,
    FIGHT_BUTTON,
    QUICK_DEPLOY_BUTTON,
    STAGE_MAP_MARKER,
    VICTORY_TITLE,
)
from adb_auto_player.games.clash_of_critters.badge_dojo import master_dialog_shown
from adb_auto_player.games.clash_of_critters.clone_farming import (
    CAMP_DIG_PINBALL,
    CAMP_TAB,
    CATCH_GIVE_UP_BUTTON,
    CATCH_MACHINE,
    CONFIRM_BUTTON,
    DEPLOY_MORE_POPUP,
    EVOLVE_ARROW,
    EVOLVE_BUTTON,
    PINBALL_TAB,
    RAID_BACK_BUTTON,
    TATARI_FILTER,
    TUTORIAL_AUTO_BACK_BUTTON,
    TUTORIAL_AUTO_FIGHT_TIP,
    TUTORIAL_BACK_BUTTON,
    TUTORIAL_DRAG_FIRST_TIP,
    TUTORIAL_DRAG_SECOND_TIP,
    TUTORIAL_FRONT_LINE_TIP,
    TUTORIAL_GOAL_POPUP,
    launch_budget,
    parse_bi_balance,
    parse_level,
)
from adb_auto_player.games.clash_of_critters.main import ClashOfCritters
from adb_auto_player.games.clash_of_critters.settings import (
    CloneFarmingSettings,
    Settings,
)
from adb_auto_player.registries import COMMAND_REGISTRY

MODULE = "clash_of_critters"
TEMPLATE_DIR = Path(clone_farming.__file__).parent / "templates"
DATA_DIR = Path(__file__).parent / "data" / "clone_farming"
SCREENS = [
    "tut_dialog",
    "tut_drag1",
    "tut_drag2",
    "tut_fight1",
    "tut_move_zapup",
    "tut_fight2",
    "tut_victory1",
    "tut_goal_popup",
    "prep_1_3",
    "tut_auto_fight",
    "tut_auto_back",
    "camp_dig",
    "camp_after_dig",
    "pinball",
    "pinball_level_6",
    "defeat",
    "surprise_reward",
    "raid_dialog",
    "raid_result",
    "new_tatari_card",
    "new_tatari_confirm",
    "tatari_collection",
    "tatari_collection_evolve",
    "tatari_evolve",
    "tatari_evolved",
    "deploy_more_popup",
    "catch_machine",
    "catch_trade",
    "catch_caught",
    "new_tatari_card_2",
    "event_ranking",
]
SHOWN_ON = [
    (TUTORIAL_DRAG_FIRST_TIP, {"tut_drag1"}),
    (TUTORIAL_DRAG_SECOND_TIP, {"tut_drag2"}),
    (TUTORIAL_FRONT_LINE_TIP, {"tut_move_zapup"}),
    (TUTORIAL_BACK_BUTTON, {"tut_victory1"}),
    (TUTORIAL_GOAL_POPUP, {"tut_goal_popup"}),
    (TUTORIAL_AUTO_FIGHT_TIP, {"tut_auto_fight"}),
    (TUTORIAL_AUTO_BACK_BUTTON, {"tut_auto_back"}),
    (CAMP_DIG_PINBALL, {"camp_dig"}),
    (CAMP_TAB, {"pinball", "pinball_level_6"}),
    (PINBALL_TAB, {"camp_dig", "camp_after_dig"}),
    (
        CONFIRM_BUTTON,
        {"new_tatari_confirm", "tatari_evolved", "deploy_more_popup"},
    ),
    (EVOLVE_BUTTON, {"tatari_evolve"}),
    (RAID_BACK_BUTTON, {"raid_result"}),
    (TATARI_FILTER, {"tatari_collection", "tatari_collection_evolve"}),
    (EVOLVE_ARROW, {"tatari_collection_evolve"}),
    (DEPLOY_MORE_POPUP, {"deploy_more_popup"}),
    (CATCH_MACHINE, {"catch_machine"}),
    (CATCH_GIVE_UP_BUTTON, {"catch_trade"}),
]


def _image(name: str) -> np.ndarray:
    img = cv2.imread(str(DATA_DIR / f"{name}.png"))
    assert img is not None, name
    return img


def _score(template: str, screen: str) -> float:
    tpl = cv2.imread(str(TEMPLATE_DIR / template))
    assert tpl is not None, template
    scores = cv2.matchTemplate(_image(screen), tpl, cv2.TM_CCOEFF_NORMED)
    return float(np.nan_to_num(scores, nan=-1.0).max())


def test_clone_farming_is_registered_in_the_clones_category() -> None:
    command = COMMAND_REGISTRY[MODULE][f"{MODULE}.clone_farming"]
    assert command.menu_item is not None
    assert command.menu_item.label == "Clone Farming"
    assert command.menu_item.category == "Clones"


def test_clone_farming_runs_the_auto_battle_with_the_tutorial_step() -> None:
    bot = ClashOfCritters.__new__(ClashOfCritters)
    bot._run_auto_battle = MagicMock()
    bot.clone_farming()
    bot._run_auto_battle.assert_called_once_with(extra_step=bot._clone_step)


@pytest.mark.parametrize("template, shown_on", SHOWN_ON)
def test_tutorial_template_matches_only_its_own_screen(
    template: str, shown_on: set[str]
) -> None:
    for screen in SCREENS:
        score = _score(template, screen)
        if screen in shown_on:
            assert score >= 0.9, f"{template} on {screen}: {score:.2f}"
        else:
            assert score < 0.7, f"{template} on {screen}: {score:.2f}"


def test_tutorial_dialog_is_seen_only_on_white_bottom_boxes() -> None:
    # The in-fight tip is a white bottom box too: the tips are checked first.
    for screen in SCREENS:
        expected = screen in {"tut_dialog", "tut_auto_fight", "raid_dialog"}
        assert master_dialog_shown(_image(screen)) == expected, screen


class _Bot(ClashOfCritters):
    settings = Settings()  # default settings instead of the profile files


def _bot_seeing(found: set[str]) -> ClashOfCritters:
    """A bot whose screen shows no dialog and exactly the ``found`` templates."""
    bot = _Bot.__new__(_Bot)
    bot.get_screenshot = MagicMock(return_value=np.zeros((1920, 1080, 3), np.uint8))
    bot.find_any_template = MagicMock(
        side_effect=lambda names, **_: (
            MagicMock(template=next(n for n in names if n in found))
            if any(n in found for n in names)
            else None
        )
    )
    bot.tap = MagicMock()
    bot._drag_card = MagicMock()
    bot._tutorial_used = set()
    bot._balance_checked = False
    bot._losses = 0
    bot._on_defeat = False
    bot._upgrade_pending = False
    bot._launch_spent = 0
    bot._out_of_budget = False
    bot._stop_requested = False
    return bot


def test_prep_screen_without_quick_deploy_presses_fight() -> None:
    bot = _bot_seeing({FIGHT_BUTTON})
    assert bot._tutorial_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (540, 1805)


@pytest.mark.parametrize("other", [QUICK_DEPLOY_BUTTON, STAGE_MAP_MARKER])
def test_fight_is_left_to_the_auto_battle(other: str) -> None:
    bot = _bot_seeing({FIGHT_BUTTON, other})
    assert not bot._tutorial_step()
    bot.tap.assert_not_called()


def test_drag_tip_deploys_the_first_card() -> None:
    bot = _bot_seeing({TUTORIAL_DRAG_FIRST_TIP, FIGHT_BUTTON})
    assert bot._tutorial_step()
    card, cell = bot._drag_card.call_args.args
    assert (card.x, card.y, cell.x, cell.y) == (110, 1290, 540, 900)
    bot.tap.assert_not_called()


def test_auto_fight_tip_wins_over_the_dialog_box() -> None:
    bot = _bot_seeing({TUTORIAL_AUTO_FIGHT_TIP})
    bot.get_screenshot = MagicMock(return_value=_image("tut_auto_fight"))
    assert bot._tutorial_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (1000, 1680)


def test_auto_fight_back_button_is_pressed_once_only() -> None:
    bot = _bot_seeing({TUTORIAL_AUTO_BACK_BUTTON})
    assert bot._tutorial_step()
    assert not bot._tutorial_step()
    assert bot.tap.call_count == 1


def test_dig_spot_is_tapped_where_it_is_found() -> None:
    bot = _bot_seeing({CAMP_DIG_PINBALL})
    assert bot._clone_step()
    assert bot.tap.call_args.args[0].template == CAMP_DIG_PINBALL


@pytest.mark.parametrize(
    "text, expected",
    [("150/180", 150), ("181 / 180", 181), ("1,50", None), ("", None)],
)
def test_bi_balance_is_the_number_before_the_slash(
    text: str, expected: int | None
) -> None:
    assert parse_bi_balance(text) == expected


def test_bi_balance_is_read_from_the_pinball_screen() -> None:
    bot = _bot_seeing(set())
    bot.get_screenshot = MagicMock(return_value=_image("pinball"))
    assert bot.read_bi_balance() == 150


def test_camp_screen_opens_the_pinball_screen_once() -> None:
    bot = _bot_seeing({PINBALL_TAB})
    assert bot._balance_step()
    assert bot.tap.call_args.args[0].template == PINBALL_TAB


def test_pinball_screen_logs_the_balance_and_leaves_it_to_the_auto_battle() -> None:
    bot = _bot_seeing({CAMP_TAB, PINBALL_TAB})
    bot.read_bi_balance = MagicMock(return_value=150)
    assert not bot._balance_step()
    bot.read_bi_balance.assert_called_once()
    # Checked once per run: the camp screen no longer opens the pinball screen.
    bot.find_any_template.side_effect = None
    assert not bot._balance_step()
    bot.tap.assert_not_called()


def _see(bot: ClashOfCritters, found: set[str]) -> None:
    bot.find_any_template.side_effect = lambda names, **_: (
        MagicMock(template=next(n for n in names if n in found))
        if any(n in found for n in names)
        else None
    )


def test_third_loss_in_a_row_opens_the_upgrade() -> None:
    bot = _bot_seeing(set())
    for _ in range(2):
        _see(bot, {DEFEAT_TITLE})
        assert not bot._loss_step()  # the auto battle presses Thử Lại
        assert not bot._loss_step()  # same defeat screen again: not a new loss
        _see(bot, set())
        assert not bot._loss_step()
    assert bot._losses == 2
    _see(bot, {DEFEAT_TITLE})
    assert bot._loss_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (845, 1660)
    assert bot._upgrade_pending
    assert bot._losses == 0


def test_a_win_resets_the_losses() -> None:
    bot = _bot_seeing({DEFEAT_TITLE})
    bot._loss_step()
    _see(bot, {VICTORY_TITLE})
    bot._loss_step()
    assert bot._losses == 0


@pytest.mark.parametrize("spent, out", [(20_000, False), (10, True)])
def test_blocked_without_budget_stops_the_run(spent: int, out: bool) -> None:
    bot = _bot_seeing({DEFEAT_TITLE})
    bot._losses = 2
    bot._launch_spent = spent
    bot._out_of_budget = out
    assert bot._loss_step()
    assert bot._stop_requested
    bot.tap.assert_not_called()


_CAPPED = CloneFarmingSettings(
    max_launch_bi_per_block=40, max_launch_bi_per_run=120, min_bi_balance=50
)


@pytest.mark.parametrize(
    "balance, spent, expected",
    [(150, 0, 40), (70, 0, 20), (50, 0, 0), (30, 0, 0), (150, 100, 20), (150, 130, 0)],
)
def test_launch_budget_keeps_the_caps_and_the_floor(
    balance: int, spent: int, expected: int
) -> None:
    assert launch_budget(balance, spent, _CAPPED) == expected


def test_default_budget_spends_down_to_zero() -> None:
    assert launch_budget(150, 0, CloneFarmingSettings()) == 150


@pytest.mark.parametrize(
    "text, expected", [("6 1540/4000", 6), ("12 940/2300", 12), ("940/2300", None)]
)
def test_level_is_the_number_before_the_exp(text: str, expected: int | None) -> None:
    assert parse_level(text) == expected


def test_level_is_read_from_the_pinball_screen() -> None:
    bot = _bot_seeing(set())
    bot.get_screenshot = MagicMock(return_value=_image("pinball_level_6"))
    assert bot._read_level() == 6


def _launching_bot(balances: list[int], levels: list[int]) -> ClashOfCritters:
    bot = _bot_seeing({CAMP_TAB})
    bot.read_bi_balance = MagicMock(side_effect=balances)
    bot._read_level = MagicMock(side_effect=levels)
    bot.hold = MagicMock()
    return bot


def test_launches_stop_at_the_target_level(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _launching_bot([150, 140, 125], [68, 69, 70])
    assert bot._launch_for_level() == 25
    assert bot.hold.call_count == 2
    assert bot._launch_spent == 25


def test_no_launch_at_the_target_level() -> None:
    bot = _launching_bot([150], [70])
    assert bot._launch_for_level() == 0
    bot.hold.assert_not_called()


def test_launches_stop_at_the_budget(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    monkeypatch.setattr(_Bot, "settings", Settings(clone_farming=_CAPPED))
    # Floor 50: from 62 only 12 bi may go; the second hold overshoots a little.
    bot = _launching_bot([62, 55, 48], [5, 5, 5])
    assert bot._launch_for_level() == 14
    assert bot.hold.call_count == 2


def test_no_launch_at_the_floor(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _bot_seeing({CAMP_TAB})
    bot._upgrade_pending = True
    bot.read_bi_balance = MagicMock(return_value=0)
    bot._read_level = MagicMock(return_value=5)
    bot.hold = MagicMock()
    assert bot._upgrade_step()
    bot.hold.assert_not_called()
    assert bot._out_of_budget


def test_unknown_popup_gets_the_top_tap_then_the_bottom_x(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _bot_seeing(set())
    bot.find_any_template.side_effect = lambda names, **_: (
        MagicMock(template=CAMP_TAB) if bot.tap.call_count >= 2 else None
    )
    assert bot._clear_popups(CAMP_TAB)
    taps = [(c.args[0].x, c.args[0].y) for c in bot.tap.call_args_list]
    assert taps == [(540, 200), (540, 1845)]
