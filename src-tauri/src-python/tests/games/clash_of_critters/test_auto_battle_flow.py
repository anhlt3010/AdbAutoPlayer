"""Tests for the Clash of Critters auto battle state machine."""

import logging
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

import pytest
from adb_auto_player.games.clash_of_critters import auto_battle
from adb_auto_player.games.clash_of_critters.auto_battle import (
    AUTO_FIGHT_BUTTON,
    BATTLE_REPORT_RETRY_BUTTON,
    BATTLE_REPORT_TITLE,
    CONTINUE_BUTTON,
    DEFEAT_TITLE,
    FIGHT_BUTTON,
    HUB_BATTLE_BUTTON,
    MISSING_TATARI_CONFIRM,
    MISSING_TATARI_TITLE,
    PINBALL_REWARD_CLOSE,
    PINBALL_REWARD_GEM,
    PINBALL_REWARD_CONFIRM,
    PINBALL_REWARD_UNLOCKED,
    PINBALL_REWARD_UNLOCKED_TITLE,
    PREP_REPORT_ICON,
    QUICK_DEPLOY_BUTTON,
    RETRY_BUTTON,
    STAGE_MAP_MARKER,
    VICTORY_TITLE,
    AutoBattleMixin,
)
from adb_auto_player.games.clash_of_critters.deploy import DeployResult
from adb_auto_player.games.clash_of_critters.formation import (
    Formation,
    FormationUnit,
    StageId,
)
from adb_auto_player.games.clash_of_critters.settings import Settings

STARTUP_WAIT = 7
IDLE_LIMIT = 100
MAX_ATTEMPTS = 2
BOSS = StageId(15, 50)
NORMAL = StageId(15, 49)


class _Bot(AutoBattleMixin):
    """Concrete mixin (Game leaves `settings` abstract, `device` a property)."""

    device = None
    settings = None  # replaced per instance

    def _tap_common_button(self) -> bool:
        return False


def _match(template: str) -> SimpleNamespace:
    return SimpleNamespace(template=template)


def xy(point) -> tuple[int, int]:
    """Point equality is always true in this repo, so compare coordinates."""
    return point.x, point.y


@pytest.fixture
def bot() -> MagicMock:
    """AutoBattleMixin instance with every device-facing method mocked."""
    game = object.__new__(_Bot)
    settings = Settings()
    settings.auto_battle.startup_wait_seconds = STARTUP_WAIT
    settings.auto_battle.idle_limit_seconds = IDLE_LIMIT
    settings.auto_battle.max_formation_attempts = MAX_ATTEMPTS
    game.settings = settings
    game.is_game_running = MagicMock(return_value=True)
    game.start_game = MagicMock()
    game.tap = MagicMock()
    game._tap_common_button = MagicMock(return_value=False)
    game._read_stage = MagicMock(return_value=NORMAL)
    game._deploy_formation = MagicMock(return_value=DeployResult(15, 15))
    game._read_deployed_count = MagicMock(return_value=15)
    game.find_any_template = MagicMock(return_value=None)
    game.template_dir = MagicMock()
    game._screens: set[str] = set()
    return game


class _Clock:
    now = 1000.0


@pytest.fixture(autouse=True)
def clock():
    """A clock the tests move by hand."""
    fake = _Clock()
    with patch.object(auto_battle, "monotonic", side_effect=lambda: fake.now):
        yield fake


@pytest.fixture(autouse=True)
def no_sleep():
    """Never really sleep; expose the patched sleep to tests."""
    with patch.object(auto_battle, "sleep") as sleep:
        yield sleep


@pytest.fixture(autouse=True)
def a_formation():
    """Every stage has a formation file unless a test says otherwise."""
    formation = Formation(BOSS, (FormationUnit(1, 1, "fire-3", "fire-3-2", 2, False),))
    with (
        patch.object(auto_battle, "get_api"),
        patch.object(auto_battle, "load_formations", return_value=(formation,)) as load,
    ):
        yield load


def _formation(index: int) -> Formation:
    """A formation that differs from the others by its evolution."""
    unit = FormationUnit(1, 1, "fire-3", f"fire-3-{index + 1}", 2, False)
    return Formation(BOSS, (unit,), index=index)


def _show(bot: MagicMock, *templates: str) -> None:
    """Make exactly these templates visible on screen."""
    present = {t: _match(t) for t in templates}

    def find(wanted: list[str], **_: object) -> SimpleNamespace | None:
        for template in wanted:
            if template in present:
                return present[template]
        return None

    bot.find_any_template.side_effect = find


def _tapped(bot: MagicMock) -> list[str | tuple[int, int]]:
    """What was tapped: a template name or a point's coordinates."""
    out: list[str | tuple[int, int]] = []
    for c in bot.tap.call_args_list:
        target = c.args[0]
        out.append(target.template if hasattr(target, "template") else xy(target))
    return out


# --- game and generic screens --------------------------------------------------------


def test_restarts_game_when_not_running(bot: MagicMock, no_sleep: MagicMock) -> None:
    bot.is_game_running.return_value = False
    assert bot._auto_battle_step() is True
    bot.start_game.assert_called_once()
    no_sleep.assert_called_once_with(STARTUP_WAIT)
    bot.tap.assert_not_called()


def test_common_button_takes_priority(bot: MagicMock) -> None:
    bot._tap_common_button.return_value = True
    _show(bot, HUB_BATTLE_BUTTON)
    assert bot._auto_battle_step() is True
    bot.tap.assert_not_called()


def test_camp_screen_opens_the_stage_map(bot: MagicMock) -> None:
    _show(bot, HUB_BATTLE_BUTTON)
    bot._auto_battle_step()
    assert _tapped(bot) == [HUB_BATTLE_BUTTON]


def test_stage_map_presses_the_start_button(bot: MagicMock) -> None:
    _show(bot, STAGE_MAP_MARKER)
    bot._auto_battle_step()
    assert _tapped(bot) == [(540, 1690)]


def test_defeat_taps_retry(bot: MagicMock) -> None:
    _show(bot, DEFEAT_TITLE, RETRY_BUTTON)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [RETRY_BUTTON]


def test_victory_taps_continue(bot: MagicMock) -> None:
    _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [CONTINUE_BUTTON]


def test_a_victory_ends_the_preparation_visit(bot: MagicMock) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
    bot._auto_battle_step()
    bot._read_stage.return_value = StageId(15, 48)  # the next stage
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    # The next stage is a new visit: Quick Deploy is pressed again.
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON, CONTINUE_BUTTON, QUICK_DEPLOY_BUTTON]


def test_stops_when_the_victory_screen_cannot_be_left(bot: MagicMock) -> None:
    _show(bot, VICTORY_TITLE)  # the continue button is not found
    assert POLLS_BEFORE_STUCK <= _steps_until_stop(bot) <= POLLS_BEFORE_STUCK + 1


# --- the preparation screen ----------------------------------------------------------


def test_normal_stage_uses_quick_deploy_once_then_fights(bot: MagicMock) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    bot._auto_battle_step()
    bot._auto_battle_step()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, FIGHT_BUTTON]
    bot._deploy_formation.assert_not_called()


def test_the_automatic_fight_label_is_pressed_too(bot: MagicMock) -> None:
    # Later stages show "Tự Động Chiến Đấu" on the fight button.
    _show(bot, QUICK_DEPLOY_BUTTON, AUTO_FIGHT_BUTTON)
    bot._auto_battle_step()
    bot._auto_battle_step()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON, AUTO_FIGHT_BUTTON]


def test_boss_stage_deploys_the_formation_then_fights(bot: MagicMock) -> None:
    bot._read_stage.return_value = BOSS
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    assert bot._auto_battle_step() is True
    bot._deploy_formation.assert_called_once()
    assert _tapped(bot) == [FIGHT_BUTTON]


def test_quick_deploy_comes_first_even_when_the_report_icon_shows(
    bot: MagicMock,
) -> None:
    # The stage may have been lost before (an earlier run, another deploy), but Quick
    # Deploy was never pressed for it in this run.
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot._auto_battle_step()
    bot._deploy_formation.assert_not_called()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]


def test_the_formation_is_used_once_quick_deploy_used_up_its_fights(
    bot: MagicMock,
) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()  # Quick Deploy
    bot._auto_battle_step()  # Fight
    _show(bot)  # the fight, lost
    bot._auto_battle_step()
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot._auto_battle_step()  # second fight with Quick Deploy
    bot._deploy_formation.assert_not_called()
    _show(bot)
    bot._auto_battle_step()
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot._auto_battle_step()
    bot._deploy_formation.assert_called_once()


def test_every_stage_gets_its_own_quick_deploy(bot: MagicMock) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()  # Quick Deploy for 15-49
    bot._auto_battle_step()
    _show(bot)
    bot._auto_battle_step()
    bot._read_stage.return_value = StageId(15, 48)
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot.tap.reset_mock()
    bot._auto_battle_step()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]
    bot._deploy_formation.assert_not_called()


def test_unreadable_stage_falls_back_to_quick_deploy(bot: MagicMock) -> None:
    bot._read_stage.return_value = None
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot._auto_battle_step()
    bot._deploy_formation.assert_not_called()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]


def test_missing_formation_falls_back_to_quick_deploy(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = ()
    bot._read_stage.return_value = BOSS
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    bot._deploy_formation.assert_not_called()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]


def test_nothing_placed_means_no_fight_and_stop(bot: MagicMock) -> None:
    bot._read_stage.return_value = BOSS
    bot._deploy_formation.return_value = DeployResult(0, 0)
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    assert bot._auto_battle_step() is False
    assert _tapped(bot) == []


# --- trying the formation again and again --------------------------------------------


def _boss_visit(bot: MagicMock) -> bool:
    bot._read_stage.return_value = BOSS
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    result = bot._auto_battle_step()
    _show(bot)  # the fight itself: no known screen
    bot._auto_battle_step()
    return result


def test_formation_attempts_are_capped(bot: MagicMock) -> None:
    results = [_boss_visit(bot) for _ in range(MAX_ATTEMPTS + 1)]
    assert results == [True] * MAX_ATTEMPTS + [False]
    assert bot._deploy_formation.call_count == 1  # the retries do not redeploy


def test_attempts_start_again_on_a_new_stage(bot: MagicMock) -> None:
    for _ in range(MAX_ATTEMPTS):
        _boss_visit(bot)
    bot._read_stage.return_value = StageId(15, 60)
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    assert bot._auto_battle_step() is True
    assert bot._deploy_formation.call_count == 2


# --- several formations: one after the other, a retry never redeploys ----------------


def _visit(bot: MagicMock, stage: StageId | None, lost: bool = True) -> bool:
    """One preparation visit (the fight button pressed), then the fight itself."""
    bot._read_stage.return_value = stage
    screens = [QUICK_DEPLOY_BUTTON, FIGHT_BUTTON]
    if lost:
        screens.append(PREP_REPORT_ICON)
    _show(bot, *screens)
    result = bot._auto_battle_step()
    _show(bot)
    bot._auto_battle_step()
    return result


def test_a_retry_of_the_same_formation_does_not_deploy_again(bot: MagicMock) -> None:
    assert _visit(bot, BOSS, lost=False) is True
    assert _visit(bot, BOSS) is True
    assert bot._deploy_formation.call_count == 1
    assert _tapped(bot).count(FIGHT_BUTTON) == MAX_ATTEMPTS


def test_the_next_formation_is_deployed_after_the_attempts_are_used(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    for _ in range(MAX_ATTEMPTS):
        _visit(bot, BOSS)
    assert bot._deploy_formation.call_count == 1
    _visit(bot, BOSS)
    assert bot._deploy_formation.call_count == 2
    assert bot._deploy_formation.call_args.args[0] == _formation(1)


def test_all_formations_used_up_stops(bot: MagicMock, a_formation: MagicMock) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    results = [_visit(bot, BOSS) for _ in range(MAX_ATTEMPTS * 2 + 1)]
    assert results == [True] * (MAX_ATTEMPTS * 2) + [False]
    assert bot._deploy_formation.call_count == 2


def test_a_normal_stage_plays_quick_deploy_then_the_formations(
    bot: MagicMock,
) -> None:
    _visit(bot, NORMAL, lost=False)
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]
    bot.tap.reset_mock()
    _visit(bot, NORMAL)  # second Quick Deploy fight: only Fight is pressed
    assert _tapped(bot) == [FIGHT_BUTTON]
    bot._deploy_formation.assert_not_called()
    _visit(bot, NORMAL)  # the formation
    _visit(bot, NORMAL)
    assert bot._deploy_formation.call_count == 1
    assert _visit(bot, NORMAL) is False


def test_a_retry_with_an_empty_field_deploys_again(bot: MagicMock) -> None:
    _visit(bot, BOSS, lost=False)
    bot._read_deployed_count.return_value = 0
    _visit(bot, BOSS)
    assert bot._deploy_formation.call_count == 2


def test_a_later_formation_that_places_nothing_stops(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    bot._deploy_formation.side_effect = [DeployResult(15, 15), DeployResult(0, 0)]
    for _ in range(MAX_ATTEMPTS):
        _visit(bot, BOSS)
    bot.tap.reset_mock()
    assert _visit(bot, BOSS) is False
    assert _tapped(bot) == []


def test_a_win_clears_the_plan_of_the_stage(bot: MagicMock) -> None:
    _visit(bot, BOSS, lost=False)
    _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
    bot._auto_battle_step()
    _visit(bot, BOSS, lost=False)  # the same stage again, a new run of it
    assert bot._deploy_formation.call_count == 2


def test_an_unreadable_visit_keeps_the_plan_of_the_stage(bot: MagicMock) -> None:
    _visit(bot, BOSS, lost=False)
    _visit(bot, None)  # Quick Deploy, not part of the plan
    bot.tap.reset_mock()
    _visit(bot, BOSS)
    assert bot._deploy_formation.call_count == 1
    assert _tapped(bot) == [FIGHT_BUTTON]


# --- quick deploy is pressed once per visit ------------------------------------------


def test_quick_deploy_is_pressed_again_on_the_next_visit(bot: MagicMock) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    bot._auto_battle_step()
    _show(bot)  # the fight itself: no known screen
    bot._auto_battle_step()
    bot._read_stage.return_value = StageId(15, 48)  # won: the next stage
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, QUICK_DEPLOY_BUTTON]


# --- keeping the formation after a win ---------------------------------------------


def _boss_fight_and_win(bot: MagicMock) -> None:
    """A boss stage: formation deployed, the fight, then the victory screen."""
    bot._read_stage.return_value = BOSS
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    _show(bot)  # the fight
    bot._auto_battle_step()
    _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
    bot._auto_battle_step()
    _show(bot)  # the stage map, the next preparation screen ...
    bot._auto_battle_step()


def _enable_keeping(bot: MagicMock) -> None:
    """The option is off by default; the tests of keeping the field turn it on."""
    bot.settings.auto_battle.keep_formation_after_win = True


def test_by_default_a_normal_stage_after_a_boss_win_uses_quick_deploy(
    bot: MagicMock,
) -> None:
    _boss_fight_and_win(bot)
    bot.tap.reset_mock()
    _next_stage(bot)
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]
    assert bot._deploy_formation.call_count == 1


def _next_stage(bot: MagicMock, stage: StageId = NORMAL) -> None:
    bot._read_stage.return_value = stage
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()


def test_after_a_win_with_the_formation_the_next_stage_keeps_it(
    bot: MagicMock,
) -> None:
    _enable_keeping(bot)
    _boss_fight_and_win(bot)
    bot.tap.reset_mock()
    _next_stage(bot)
    assert _tapped(bot) == [FIGHT_BUTTON]  # no Quick Deploy
    assert bot._deploy_formation.call_count == 1  # the boss's, not a new one


def test_the_formation_is_kept_for_every_following_stage(bot: MagicMock) -> None:
    _enable_keeping(bot)
    _boss_fight_and_win(bot)
    bot.tap.reset_mock()
    for number in (51, 52, 53):
        _next_stage(bot, StageId(15, number))
        _show(bot)
        bot._auto_battle_step()  # the fight
        _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
        bot._auto_battle_step()
        _show(bot)
        bot._auto_battle_step()
    assert QUICK_DEPLOY_BUTTON not in _tapped(bot)
    assert bot._deploy_formation.call_count == 1


def test_after_a_win_with_quick_deploy_the_next_stage_uses_it_again(
    bot: MagicMock,
) -> None:
    _next_stage(bot, NORMAL)  # Quick Deploy
    bot._auto_battle_step()  # Fight
    _show(bot, VICTORY_TITLE, CONTINUE_BUTTON)
    bot._auto_battle_step()
    _show(bot)
    bot._auto_battle_step()
    bot.tap.reset_mock()
    _next_stage(bot, StageId(15, 48))
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]


def test_a_new_boss_deploys_its_own_formation(bot: MagicMock) -> None:
    _enable_keeping(bot)
    _boss_fight_and_win(bot)
    _next_stage(bot, StageId(15, 60))
    assert bot._deploy_formation.call_count == 2


def test_a_loss_ends_keeping_the_formation(bot: MagicMock) -> None:
    _enable_keeping(bot)
    _boss_fight_and_win(bot)
    _next_stage(bot)  # kept formation, the fight ...
    _show(bot, DEFEAT_TITLE, RETRY_BUTTON)
    bot._auto_battle_step()
    _show(bot)
    bot._auto_battle_step()
    # Quick Deploy was never pressed for this stage: it comes first.
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    bot.tap.reset_mock()
    bot._auto_battle_step()
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]
    assert bot._deploy_formation.call_count == 1


def test_an_empty_field_is_not_kept(bot: MagicMock) -> None:
    _enable_keeping(bot)
    _boss_fight_and_win(bot)
    bot._read_deployed_count.return_value = 0
    bot.tap.reset_mock()
    _next_stage(bot)
    assert _tapped(bot) == [QUICK_DEPLOY_BUTTON]


# --- unknown screens (for example a won fight) ---------------------------------------


def test_stops_after_the_idle_limit_on_an_unknown_screen(
    bot: MagicMock, clock: _Clock
) -> None:
    assert bot._auto_battle_step() is True  # starts the idle timer
    clock.now += IDLE_LIMIT - 1
    assert bot._auto_battle_step() is True  # still within the limit
    clock.now += 1
    assert bot._auto_battle_step() is False  # limit reached


def test_a_known_screen_restarts_the_idle_timer(bot: MagicMock, clock: _Clock) -> None:
    bot._auto_battle_step()  # unknown: the idle timer starts
    clock.now += IDLE_LIMIT - 1
    _show(bot, HUB_BATTLE_BUTTON)
    bot._auto_battle_step()  # a known screen
    _show(bot)
    clock.now += IDLE_LIMIT - 1
    assert bot._auto_battle_step() is True  # the timer started again just now
    clock.now += IDLE_LIMIT - 1
    assert bot._auto_battle_step() is True


# --- a stage that keeps losing must not be played forever (review #1) ---------------


def _lost_visit(bot: MagicMock, stage: StageId | None) -> bool:
    """A preparation screen after a loss, handled up to the fight, then the fight."""
    bot._read_stage.return_value = stage
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON, PREP_REPORT_ICON)
    result = bot._auto_battle_step()
    if result:
        bot._auto_battle_step()  # the fight button
    _show(bot)
    bot._auto_battle_step()  # the fight itself
    return result


def test_a_lost_stage_without_a_formation_stops_after_the_limit(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = ()
    results = [_lost_visit(bot, NORMAL) for _ in range(MAX_ATTEMPTS + 1)]
    assert results == [True] * MAX_ATTEMPTS + [False]


def test_an_unreadable_stage_that_keeps_losing_stops_too(bot: MagicMock) -> None:
    results = [_lost_visit(bot, None) for _ in range(MAX_ATTEMPTS + 1)]
    assert results == [True] * MAX_ATTEMPTS + [False]


def test_lost_visits_start_again_on_a_new_stage(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = ()
    for _ in range(MAX_ATTEMPTS):
        _lost_visit(bot, NORMAL)
    assert _lost_visit(bot, StageId(15, 48)) is True


# --- a known screen that never changes (review #2) ----------------------------------

POLLS_BEFORE_STUCK = IDLE_LIMIT // 2  # the default poll interval is 2 seconds


def _steps_until_stop(bot: MagicMock) -> int:
    """How many steps until the auto battle stops (a few more than the limit)."""
    for count in range(1, POLLS_BEFORE_STUCK * 3):
        if not bot._auto_battle_step():
            return count
    return -1


def test_stops_when_the_defeat_screen_cannot_be_left(bot: MagicMock) -> None:
    _show(bot, DEFEAT_TITLE)  # the retry button is not found
    assert POLLS_BEFORE_STUCK <= _steps_until_stop(bot) <= POLLS_BEFORE_STUCK + 1


def test_stops_when_the_stage_map_tap_does_nothing(bot: MagicMock) -> None:
    _show(bot, STAGE_MAP_MARKER)
    assert POLLS_BEFORE_STUCK <= _steps_until_stop(bot) <= POLLS_BEFORE_STUCK + 1


def test_stops_when_the_fight_button_is_never_found(bot: MagicMock) -> None:
    _show(bot, QUICK_DEPLOY_BUTTON)
    assert POLLS_BEFORE_STUCK <= _steps_until_stop(bot) <= POLLS_BEFORE_STUCK + 1


def test_changing_screens_do_not_count_as_stuck(bot: MagicMock) -> None:
    for _ in range(POLLS_BEFORE_STUCK * 2):
        _show(bot, HUB_BATTLE_BUTTON)
        assert bot._auto_battle_step() is True
        _show(bot, STAGE_MAP_MARKER)
        assert bot._auto_battle_step() is True


# --- one preparation visit is handled once (review #11) -----------------------------


def test_the_formation_is_not_deployed_twice_in_one_visit(bot: MagicMock) -> None:
    bot._read_stage.return_value = BOSS
    _show(bot, QUICK_DEPLOY_BUTTON, FIGHT_BUTTON)
    bot._auto_battle_step()
    bot._auto_battle_step()  # the preparation screen is still there (slow start)
    bot._deploy_formation.assert_called_once()
    assert _tapped(bot) == [FIGHT_BUTTON, FIGHT_BUTTON]


# --- the pinball reward upgrade screen (it can open after a boss stage) ---------------


def test_the_pinball_reward_templates_exist() -> None:
    templates = Path(auto_battle.__file__).parent / "templates"
    assert (templates / PINBALL_REWARD_GEM).is_file()
    assert (templates / PINBALL_REWARD_CLOSE).is_file()
    assert (templates / PINBALL_REWARD_UNLOCKED).is_file()


def test_the_pinball_reward_screen_is_closed_with_the_x(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_GEM, PINBALL_REWARD_CLOSE)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [PINBALL_REWARD_CLOSE]


def test_an_unlocked_reward_is_tapped_before_the_x(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_GEM, PINBALL_REWARD_UNLOCKED, PINBALL_REWARD_CLOSE)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [PINBALL_REWARD_UNLOCKED]


def test_the_unlocked_popup_is_confirmed(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_UNLOCKED_TITLE, PINBALL_REWARD_CONFIRM)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [PINBALL_REWARD_CONFIRM]


def test_the_confirm_button_alone_is_not_tapped(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_CONFIRM)
    bot._auto_battle_step()
    bot.tap.assert_not_called()


def test_the_missing_tatari_templates_exist() -> None:
    templates = Path(auto_battle.__file__).parent / "templates"
    assert (templates / MISSING_TATARI_TITLE).is_file()
    assert (templates / MISSING_TATARI_CONFIRM).is_file()


def test_the_missing_tatari_popup_is_confirmed(bot: MagicMock) -> None:
    _show(bot, MISSING_TATARI_TITLE, MISSING_TATARI_CONFIRM)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [MISSING_TATARI_CONFIRM]


def test_the_missing_tatari_button_alone_is_not_tapped(bot: MagicMock) -> None:
    _show(bot, MISSING_TATARI_CONFIRM)
    bot._auto_battle_step()
    bot.tap.assert_not_called()


def test_the_pinball_confirm_is_not_the_missing_tatari_one(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_CONFIRM)
    bot._auto_battle_step()
    bot.tap.assert_not_called()


def test_the_missing_tatari_title_without_the_button_taps_nothing(
    bot: MagicMock,
) -> None:
    _show(bot, MISSING_TATARI_TITLE)
    assert bot._auto_battle_step() is True
    bot.tap.assert_not_called()


def test_the_missing_tatari_popup_is_not_a_stuck_screen(bot: MagicMock) -> None:
    _show(bot, MISSING_TATARI_TITLE, MISSING_TATARI_CONFIRM)
    bot._same_screen = QUICK_DEPLOY_BUTTON
    bot._same_screen_polls = IDLE_LIMIT
    for _ in range(IDLE_LIMIT):
        assert bot._auto_battle_step() is True
    assert bot._same_screen is None


def test_a_common_button_comes_before_the_missing_tatari_popup(
    bot: MagicMock,
) -> None:
    _show(bot, MISSING_TATARI_TITLE, MISSING_TATARI_CONFIRM)
    bot._tap_common_button.return_value = True
    assert bot._auto_battle_step() is True
    bot.tap.assert_not_called()


def test_the_unlocked_banner_alone_is_not_tapped(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_UNLOCKED)
    bot._auto_battle_step()
    bot.tap.assert_not_called()


def test_the_x_alone_is_not_tapped(bot: MagicMock) -> None:
    # The bottom bar with the X also shows on the defeat and stage map screens.
    _show(bot, DEFEAT_TITLE, RETRY_BUTTON, PINBALL_REWARD_CLOSE)
    bot._auto_battle_step()
    assert _tapped(bot) == [RETRY_BUTTON]


def test_the_reward_screen_without_the_x_taps_nothing(bot: MagicMock) -> None:
    _show(bot, PINBALL_REWARD_GEM)
    bot._auto_battle_step()
    bot.tap.assert_not_called()


def test_a_common_button_comes_before_the_reward_screen(bot: MagicMock) -> None:
    bot._tap_common_button.return_value = True
    _show(bot, PINBALL_REWARD_GEM, PINBALL_REWARD_CLOSE)
    assert bot._auto_battle_step() is True
    bot.tap.assert_not_called()


# --- the battle report screen (after Chiến Đấu on camp / pinball) ---------------


def test_the_battle_report_templates_exist() -> None:
    templates = Path(auto_battle.__file__).parent / "templates"
    assert (templates / BATTLE_REPORT_TITLE).is_file()
    assert (templates / BATTLE_REPORT_RETRY_BUTTON).is_file()


def test_the_battle_report_is_left_with_retry_not_the_x(bot: MagicMock) -> None:
    _show(bot, BATTLE_REPORT_TITLE, BATTLE_REPORT_RETRY_BUTTON, PINBALL_REWARD_CLOSE)
    assert bot._auto_battle_step() is True
    assert _tapped(bot) == [BATTLE_REPORT_RETRY_BUTTON]


# --- a formation that cannot be filled ------------------------------------------


def test_an_incomplete_formation_moves_on_to_the_next_one(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    bot._deploy_formation.side_effect = [DeployResult(10, 15), DeployResult(15, 15)]
    assert _visit(bot, BOSS, lost=False) is True
    assert bot._deploy_formation.call_count == 2
    assert bot._deploy_formation.call_args.args[0] == _formation(1)
    assert _tapped(bot).count(FIGHT_BUTTON) == 1


def test_the_last_incomplete_formation_stops_without_fighting(
    bot: MagicMock, a_formation: MagicMock, caplog: pytest.LogCaptureFixture
) -> None:
    a_formation.return_value = (_formation(0),)
    bot._deploy_formation.return_value = DeployResult(10, 15)
    assert _visit(bot, BOSS, lost=False) is False
    assert _tapped(bot) == []
    errors = [r.getMessage() for r in caplog.records if r.levelno == logging.ERROR]
    assert len(errors) == 1
    assert "10/15" in errors[0]
    assert str(BOSS) in errors[0]


def test_the_next_formation_starts_with_a_fresh_fight_count(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    bot._deploy_formation.side_effect = [DeployResult(10, 15), DeployResult(15, 15)]
    _visit(bot, BOSS, lost=False)
    for _ in range(MAX_ATTEMPTS - 1):
        assert _visit(bot, BOSS) is True
    assert bot._deploy_formation.call_count == 2
    assert _visit(bot, BOSS) is False  # all the fights of the last formation used


def test_progress_is_logged(
    bot: MagicMock, a_formation: MagicMock, caplog: pytest.LogCaptureFixture
) -> None:
    caplog.set_level(logging.INFO)
    a_formation.return_value = (_formation(0), _formation(1))
    _visit(bot, BOSS, lost=False)
    text = " | ".join(r.getMessage() for r in caplog.records)
    assert f"{BOSS}" in text
    assert "đội hình 1/2" in text
    assert f"lần đánh 1/{MAX_ATTEMPTS}" in text


def test_blocked_formation_goes_to_the_next_one(
    bot: MagicMock, a_formation: MagicMock
) -> None:
    a_formation.return_value = (_formation(0), _formation(1))
    bot._deploy_formation.side_effect = [
        DeployResult(0, 0, blocked=True),
        DeployResult(15, 15),
    ]
    assert _visit(bot, BOSS, lost=False) is True
    assert bot._deploy_formation.call_count == 2
    assert bot._deploy_formation.call_args.args[0] == _formation(1)
    assert _tapped(bot).count(FIGHT_BUTTON) == 1


def test_blocked_last_formation_stops(bot: MagicMock) -> None:
    bot._read_stage.return_value = BOSS
    bot._deploy_formation.return_value = DeployResult(5, 5, blocked=True)
    assert _visit(bot, BOSS, lost=False) is False
    assert _tapped(bot).count(FIGHT_BUTTON) == 0
