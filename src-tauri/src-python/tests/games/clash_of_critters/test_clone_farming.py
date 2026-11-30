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
    PREP_REPORT_ICON,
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
    POPUP_CLOSE_X,
    EVOLVE_ARROW,
    EVOLVE_BUTTON,
    PINBALL_TAB,
    RAID_BACK_BUTTON,
    RAID_BOXES,
    RAID_TARGET,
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
    "deploy_more_popup_5",
    "prep_1_10",
    "community_popup",
    "goal_popup_1_30",
    "zobo_pack",
    "first_purchase_offer",
    "raid_target",
    "raid_target_2",
    "prep_1_24",
    "prep_report_1_24",
    "raid_boxes",
    "raid_boxes_opened",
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
    (TUTORIAL_GOAL_POPUP, {"tut_goal_popup", "goal_popup_1_30"}),
    (TUTORIAL_AUTO_FIGHT_TIP, {"tut_auto_fight"}),
    (TUTORIAL_AUTO_BACK_BUTTON, {"tut_auto_back"}),
    (CAMP_DIG_PINBALL, {"camp_dig"}),
    (CAMP_TAB, {"pinball", "pinball_level_6"}),
    (PINBALL_TAB, {"camp_dig", "camp_after_dig"}),
    (
        CONFIRM_BUTTON,
        {
            "new_tatari_confirm",
            "tatari_evolved",
            "deploy_more_popup",
            "deploy_more_popup_5",
        },
    ),
    (EVOLVE_BUTTON, {"tatari_evolve"}),
    (RAID_BACK_BUTTON, {"raid_result"}),
    (TATARI_FILTER, {"tatari_collection", "tatari_collection_evolve"}),
    (EVOLVE_ARROW, {"tatari_collection_evolve"}),
    (DEPLOY_MORE_POPUP, {"deploy_more_popup", "deploy_more_popup_5"}),
    (CATCH_MACHINE, {"catch_machine"}),
    (CATCH_GIVE_UP_BUTTON, {"catch_trade"}),
    (RAID_TARGET, {"raid_target", "raid_target_2"}),
    (RAID_BOXES, {"raid_boxes", "raid_boxes_opened"}),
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
    bot._field_filled = False
    bot._reinforce_pending = False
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


def test_free_cells_are_the_empty_unlocked_cells_of_the_1_10_field() -> None:
    # A new account's field at 1-10: columns 2-4 unlocked, units on (1|3|5, 3).
    cells = {(p.x, p.y) for p in clone_farming.free_cells(_image("prep_1_10"))}
    expected = {(x, y) for x in (420, 540, 660) for y in (490, 610, 730, 850, 970)}
    assert cells == expected - {(540, 490), (540, 730), (540, 970)}


def test_undeployed_cards_skip_the_checked_cards_and_empty_slots() -> None:
    cards = [(p.x, p.y) for p in clone_farming.undeployed_cards(_image("prep_1_10"))]
    assert cards == [(287, 1285), (465, 1285), (109, 1480), (465, 1480), (643, 1480)]


def _filling_bot(counts: list[int | None]) -> ClashOfCritters:
    bot = _bot_seeing(set())
    bot.get_screenshot = MagicMock(return_value=_image("prep_1_10"))
    bot._select_element = MagicMock()
    bot._read_deployed_count = MagicMock(side_effect=counts)
    return bot


def test_fill_drops_each_card_on_a_steep_free_cell() -> None:
    # 5 cards, each drop raises the counter: before/after read per drop.
    bot = _filling_bot([3, 4, 4, 5, 5, 6, 6, 7, 7, 8])
    assert bot._fill_field() == 5
    drags = bot._drag_card.call_args_list
    assert len(drags) == 5
    targets = [(c.args[1].x, c.args[1].y) for c in drags]
    assert len(set(targets)) == 5
    for call in drags:
        card, cell = call.args
        assert clone_farming.is_steep(card, cell)
        assert call.kwargs["duration"] == 1.5


def test_fill_stops_when_drops_never_register() -> None:
    bot = _filling_bot([3] * 20)
    assert bot._fill_field() == 0
    # Two cards, two attempts each, then it gives up.
    assert bot._drag_card.call_count == 4


def test_deploy_more_popup_cancels_fills_then_confirms_next_time(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _bot_seeing({DEPLOY_MORE_POPUP})
    bot._field_filled = False
    bot._reinforce_pending = False
    bot._fill_field = MagicMock(return_value=5)
    assert bot._clone_step()
    taps = [(c.args[0].x, c.args[0].y) for c in bot.tap.call_args_list]
    assert taps == [(285, 1117), (540, 1805)]
    bot._fill_field.assert_called_once()
    bot.tap.reset_mock()
    assert bot._clone_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (795, 1117)
    # A result screen lets the next popup fill again.
    _see(bot, {DEFEAT_TITLE})
    bot._loss_step()
    assert not bot._field_filled


CLOSE_X_SCREENS = {"community_popup", "goal_popup_1_30", "zobo_pack"}
CLOSE_X_SCREENS |= {"first_purchase_offer"}
# A dark round counter of the defeat screen scores 0.74; the bot needs 0.9.
BELOW = 0.8


def test_popup_close_x_matches_only_in_the_top_right_of_popups() -> None:
    tpl = cv2.imread(str(TEMPLATE_DIR / POPUP_CLOSE_X))
    for screen in SCREENS:
        corner = _image(screen)[:384, 864:]  # the step's crop region
        score = float(cv2.matchTemplate(corner, tpl, cv2.TM_CCOEFF_NORMED).max())
        if screen in CLOSE_X_SCREENS:
            assert score >= 0.9, f"{screen}: {score:.2f}"
        else:
            assert score < BELOW, f"{screen}: {score:.2f}"


def test_popup_x_is_tapped_where_it_is_found() -> None:
    bot = _bot_seeing({POPUP_CLOSE_X})
    assert bot._clone_step()
    assert bot.tap.call_args.args[0].template == POPUP_CLOSE_X


@pytest.mark.parametrize(
    "screen, ring",
    [
        ("raid_target", (718, 1177)),  # inside the top one of two merged rings
        ("raid_target_2", (638, 1015)),  # rings cut by the screen edges
        ("camp_dig", None),
    ],
)
def test_raid_ring_point_is_inside_a_ring(screen: str, ring: tuple | None) -> None:
    found = clone_farming.find_raid_ring(_image(screen))
    assert ((found.x, found.y) if found else None) == ring


def test_raid_target_left_open_is_raided() -> None:
    bot = _bot_seeing({RAID_TARGET})
    bot.get_screenshot = MagicMock(return_value=_image("raid_target"))
    assert bot._clone_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (718, 1177)


def test_prep_report_shows_the_right_lane_broken() -> None:
    assert clone_farming.broken_lane_columns(_image("prep_report_1_24")) == [660]
    assert clone_farming.broken_lane_columns(_image("prep_1_24")) == []


def test_field_cells_tell_units_free_cells_and_trees_apart() -> None:
    cells = clone_farming.field_cells(_image("prep_1_24"))
    assert set(cells) == {
        (x, y) for x in (420, 540, 660) for y in (490, 610, 730, 850, 970)
    }
    units = {cell for cell, unit in cells.items() if unit}
    assert units == {
        (420, 490), (420, 610), (420, 730),
        (540, 490), (540, 610), (540, 730), (540, 970),
        (660, 490), (660, 610),
    }  # fmt: skip


def test_reinforcement_moves_the_back_unit_of_the_fullest_lane() -> None:
    moves = clone_farming.plan_reinforcement(_image("prep_1_24"), [660])
    assert [((a.x, a.y), (b.x, b.y)) for a, b in moves] == [((540, 970), (660, 730))]


def test_no_reinforcement_without_a_broken_lane() -> None:
    assert clone_farming.plan_reinforcement(_image("prep_1_24"), []) == []


def test_reinforce_step_reads_the_report_after_a_loss(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _bot_seeing({PREP_REPORT_ICON})
    bot.get_screenshot = MagicMock(
        side_effect=[
            _image("prep_1_10"),  # no element Zobo: the lane move is used
            _image("prep_report_1_24"),
            _image("prep_1_24"),
        ]
    )
    bot._field_move = MagicMock(return_value=True)
    assert not bot._reinforce_step()  # no loss yet
    bot._reinforce_pending = True
    assert bot._reinforce_step()
    source, target = bot._field_move.call_args.args
    assert ((source.x, source.y), (target.x, target.y)) == ((540, 970), (660, 730))
    assert not bot._reinforce_pending


def test_raid_boxes_are_tapped_one_after_the_other() -> None:
    bot = _bot_seeing({RAID_BOXES})
    bot._boxes_tapped = 0
    assert bot._clone_step()
    assert bot._clone_step()
    taps = [(c.args[0].x, c.args[0].y) for c in bot.tap.call_args_list]
    assert taps == [(135, 1360), (325, 1430)]


def test_lane_elements_are_read_from_the_enemy_badges() -> None:
    assert clone_farming.lane_elements(_image("prep_1_24")) == {
        420: "water",
        540: "grass",
    }
    assert clone_farming.lane_elements(_image("prep_1_10")) == {}


def test_card_elements_are_read_from_the_tray_icons() -> None:
    image = _image("prep_1_10")
    elements = [
        clone_farming.card_element(image, card)
        for card in clone_farming.undeployed_cards(image)
    ]
    assert elements == ["lightning", "water", "water", "water", "grass"]


def test_counter_table_follows_the_element_wheel() -> None:
    # water -> fire -> grass -> rock -> lightning -> water: each beats the next.
    assert clone_farming.COUNTER_OF["grass"] == "fire"  # seen live at 1-8
    assert clone_farming.COUNTER_OF["water"] == "lightning"


def test_fill_puts_the_counter_in_its_lane_first() -> None:
    image = _image("prep_1_10")
    cards = [
        (card, clone_farming.card_element(image, card))
        for card in clone_farming.undeployed_cards(image)
    ]
    cells = clone_farming.free_cells(image)
    plan = clone_farming.plan_fill(cards, cells, {660: "water"})
    card, drop, target = plan[0]
    # The lightning card goes first, to the front free cell of the water lane.
    assert (card.x, card.y, target.x, target.y) == (287, 1285, 660, 490)
    assert clone_farming.is_steep(card, drop)
    targets = [(t.x, t.y) for _, _, t in plan]
    assert len(set(targets)) == len(targets) == 5


def test_fill_without_elements_takes_the_front_steep_cells() -> None:
    image = _image("prep_1_10")
    cards = [(card, None) for card in clone_farming.undeployed_cards(image)]
    plan = clone_farming.plan_fill(cards, clone_farming.free_cells(image), {})
    for card, drop, target in plan:
        assert drop is target
        assert clone_farming.is_steep(card, target)


def test_first_loss_against_element_zobo_deploys_the_counters(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr(clone_farming, "sleep", lambda _: None)
    bot = _bot_seeing({PREP_REPORT_ICON})
    bot.get_screenshot = MagicMock(return_value=_image("prep_1_24"))
    bot._fill_field = MagicMock(return_value=9)
    bot._reinforce_pending = True
    bot._losses = 1
    assert bot._reinforce_step()
    point = bot.tap.call_args.args[0]
    assert (point.x, point.y) == (1000, 880)  # clear the field
    bot._fill_field.assert_called_once()


def test_a_loss_after_a_handled_prep_screen_is_counted() -> None:
    # Regression: the preparation screen was handled before _loss_step ran, so
    # the defeat flag stayed set and the next defeat was not counted.
    bot = _bot_seeing({DEFEAT_TITLE})
    bot._clone_step()
    _see(bot, {FIGHT_BUTTON})
    bot._clone_step()  # preparation screen: Chiến Đấu
    _see(bot, {DEFEAT_TITLE})
    bot._clone_step()
    assert bot._losses == 2
