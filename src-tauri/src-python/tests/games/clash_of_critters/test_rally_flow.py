"""Tests for the loop of the auto rally command."""

from pathlib import Path
from types import SimpleNamespace
from unittest.mock import MagicMock, patch

import cv2
import numpy as np
import pytest
from adb_auto_player.exceptions import GameTimeoutError
from adb_auto_player.games.clash_of_critters import rally
from adb_auto_player.games.clash_of_critters.rally import (
    HUNT_TAB_POINT,
    RALLY_BACK_POINT,
    RALLY_JOIN_BUTTON,
    RALLY_MAP_CLOSE,
    RALLY_MAP_CLOSE_POINT,
    RALLY_MEGAPHONE,
    RALLY_PENDING_BUTTON,
    CardStatus,
    RallyCard,
    RallyMixin,
    spiral_moves,
)
from adb_auto_player.games.clash_of_critters.settings import RallySettings
from adb_auto_player.models import ConfidenceValue

DATA = Path(__file__).parent / "data"
TEMPLATES = (
    Path(__file__).parents[3] / "adb_auto_player/games/clash_of_critters/templates"
)
JOIN_POINT = (600, 1800)
CARD = RallyCard(x=500, y=700, status=CardStatus.WAITING)
POLL = 2
COOLDOWN = 60
IDLE_LIMIT = 300


class _RallyBot(RallyMixin):
    """Concrete mixin (Game leaves `settings` abstract, `device` a property)."""

    device = None
    settings = None


class _Clock:
    """A fake clock: `sleep` moves it, nothing really waits."""

    def __init__(self) -> None:
        self.now = 0.0

    def monotonic(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.now += seconds


class _StopLoopError(Exception):
    """Ends an endless loop in a test."""


def _match(template: str, x: int = 0, y: int = 0) -> SimpleNamespace:
    return SimpleNamespace(template=template, x=x, y=y)


def _seen(*names: str):
    """A `find_any_template` that sees only these templates."""

    def find(templates, **_kwargs):
        for name in templates:
            if name in names:
                return _match(name)
        return None

    return find


def _settings(**fields: int) -> SimpleNamespace:
    return SimpleNamespace(
        rally=RallySettings(
            poll_seconds=POLL,
            rejoin_cooldown_seconds=COOLDOWN,
            idle_limit_seconds=IDLE_LIMIT,
            **fields,
        )
    )


@pytest.fixture
def clock():
    """Patch the clock of the module."""
    fake = _Clock()
    with (
        patch.object(rally, "sleep", fake.sleep),
        patch.object(rally, "monotonic", fake.monotonic),
    ):
        yield fake


@pytest.fixture
def bot(clock: _Clock) -> MagicMock:
    """Mixin instance with every device-facing method mocked."""
    game = object.__new__(_RallyBot)
    game.settings = _settings(max_scroll_steps=0)
    game.template_dir = TEMPLATES
    game.device = MagicMock()
    game._apply_vertical_offset = lambda point: point
    game.get_screenshot = MagicMock(return_value=np.zeros((1920, 1080, 3), np.uint8))
    game.find_any_template = MagicMock(return_value=None)
    game.wait_for_template = MagicMock()
    game.wait_for_any_template = MagicMock()
    game.tap = MagicMock()
    game._tap_common_button = MagicMock(return_value=False)
    game._open_pinball_screen = MagicMock()
    game._read_rally_cards = MagicMock(return_value=[])
    return game


def _taps(bot: MagicMock) -> list[tuple[int, int]]:
    """Coordinates of every tap, on a point or on a match."""
    return [(c.args[0].x, c.args[0].y) for c in bot.tap.call_args_list]


def _xy(point) -> tuple[int, int]:
    return (point.x, point.y)


# --- reading the cards of a real screen -------------------------------------------


@pytest.fixture
def real_bot() -> MagicMock:
    """Mixin instance that matches the real templates on a given screenshot."""
    game = object.__new__(_RallyBot)
    game.settings = _settings(max_scroll_steps=0)
    game.template_dir = TEMPLATES
    game.default_threshold = ConfidenceValue("90%")
    return game


@pytest.mark.parametrize(
    ("screen", "expected"),
    [
        (2, [CardStatus.OPEN]),
        (3, [CardStatus.FULL, CardStatus.OPEN]),
        (4, [CardStatus.WAITING, CardStatus.JOINED]),
    ],
)
def test_read_rally_cards_classifies_sample_screens(
    real_bot: MagicMock, screen: int, expected: list[CardStatus]
) -> None:
    real_bot.get_screenshot = lambda: cv2.imread(str(DATA / f"rally-{screen}.png"))
    cards = sorted(real_bot._read_rally_cards(), key=lambda card: card.y)
    assert [card.status for card in cards] == expected


# --- one visit of the map --------------------------------------------------------


def test_visit_joins_waiting_card_then_closes(bot: MagicMock) -> None:
    bot._read_rally_cards.return_value = [CARD]
    bot.wait_for_any_template.side_effect = [
        _match(RALLY_JOIN_BUTTON, *JOIN_POINT),
        _match(RALLY_PENDING_BUTTON),  # the screen changed after "Tham gia"
        _match("pinball_tab.png"),  # back on the home screen
    ]
    bot._rally_visit()
    assert _taps(bot) == [
        _xy(HUNT_TAB_POINT),
        (CARD.x, CARD.y),
        JOIN_POINT,
        _xy(RALLY_BACK_POINT),
        _xy(RALLY_MAP_CLOSE_POINT),
    ]


def test_visit_pending_screen_goes_back_without_tapping_the_button(
    bot: MagicMock,
) -> None:
    bot._read_rally_cards.return_value = [CARD]
    bot.wait_for_any_template.return_value = _match(RALLY_PENDING_BUTTON, 600, 1800)
    bot._rally_visit()
    assert _taps(bot) == [
        _xy(HUNT_TAB_POINT),
        (CARD.x, CARD.y),
        _xy(RALLY_BACK_POINT),
        _xy(RALLY_MAP_CLOSE_POINT),
    ]


def test_visit_without_candidates_only_closes(bot: MagicMock) -> None:
    bot._read_rally_cards.return_value = [
        RallyCard(300, 400, CardStatus.FULL),
        RallyCard(700, 900, CardStatus.JOINED),
    ]
    bot._rally_visit()
    assert _taps(bot) == [_xy(HUNT_TAB_POINT), _xy(RALLY_MAP_CLOSE_POINT)]


def test_visit_with_an_empty_map_only_closes(bot: MagicMock) -> None:
    bot._rally_visit()
    assert _taps(bot) == [_xy(HUNT_TAB_POINT), _xy(RALLY_MAP_CLOSE_POINT)]


def test_visit_unknown_join_screen_times_out_then_backs_out(bot: MagicMock) -> None:
    bot._read_rally_cards.return_value = [CARD]
    bot.wait_for_any_template.side_effect = GameTimeoutError("no join screen")
    bot._rally_visit()
    assert _taps(bot) == [
        _xy(HUNT_TAB_POINT),
        (CARD.x, CARD.y),
        _xy(RALLY_BACK_POINT),
        _xy(RALLY_MAP_CLOSE_POINT),
    ]


def test_visit_does_not_tap_x_while_the_map_is_not_back(bot: MagicMock) -> None:
    # The X of the map sits where "Tham gia" is on the join screen.
    bot._read_rally_cards.return_value = [CARD]
    bot.wait_for_any_template.return_value = _match(RALLY_PENDING_BUTTON)
    bot.wait_for_template.side_effect = [
        _match(RALLY_MAP_CLOSE),  # the map opened
        GameTimeoutError("still on the join screen"),
        GameTimeoutError("still on the join screen"),
    ]
    bot._rally_visit()
    assert _xy(RALLY_MAP_CLOSE_POINT) not in _taps(bot)
    assert _taps(bot).count(_xy(RALLY_BACK_POINT)) == 2


def test_visit_gives_up_when_the_map_does_not_open(bot: MagicMock) -> None:
    bot.wait_for_template.side_effect = GameTimeoutError("no map")
    bot._rally_visit()
    assert _taps(bot) == [_xy(HUNT_TAB_POINT)]
    bot._read_rally_cards.assert_not_called()


# --- scrolling the map ------------------------------------------------------------


def test_find_card_scrolls_until_candidate_found(bot: MagicMock) -> None:
    bot.settings = _settings(max_scroll_steps=8)
    bot._scroll_map = MagicMock()
    bot._read_rally_cards.side_effect = [[], [], [], [CARD]]
    assert bot._find_rally_card() is CARD
    assert [c.args[0] for c in bot._scroll_map.call_args_list] == spiral_moves(3)


def test_find_card_gives_up_after_max_scroll_steps(bot: MagicMock) -> None:
    bot.settings = _settings(max_scroll_steps=4)
    bot._scroll_map = MagicMock()
    assert bot._find_rally_card() is None
    assert bot._scroll_map.call_count == 4
    assert bot._read_rally_cards.call_count == 5
    bot._rally_visit()
    assert _taps(bot)[-1] == _xy(RALLY_MAP_CLOSE_POINT)


def test_find_card_no_scroll_when_zero_steps(bot: MagicMock) -> None:
    bot._scroll_map = MagicMock()
    assert bot._find_rally_card() is None
    bot._scroll_map.assert_not_called()
    assert bot._read_rally_cards.call_count == 1


@pytest.mark.parametrize(
    ("move", "axis", "sign"),
    [((1, 0), 0, 1), ((-1, 0), 0, -1), ((0, 1), 1, 1), ((0, -1), 1, -1)],
)
def test_scroll_map_drags_against_the_move_inside_the_map(
    bot: MagicMock, move: tuple[int, int], axis: int, sign: int
) -> None:
    bot._scroll_map(move)
    start, end = (c for c in bot.device.swipe.call_args.args[:2])
    start_xy, end_xy = (start.x, start.y), (end.x, end.y)
    # The view moves along `move`, so the content is dragged the other way.
    assert (start_xy[axis] - end_xy[axis]) * sign > 0
    assert start_xy[1 - axis] == end_xy[1 - axis]
    for x, y in (start_xy, end_xy):
        assert rally.RALLY_SWIPE_AREA[0] <= x <= rally.RALLY_SWIPE_AREA[2]
        assert rally.RALLY_SWIPE_AREA[1] <= y <= rally.RALLY_SWIPE_AREA[3]


# --- the main loop ----------------------------------------------------------------


def test_auto_rally_waits_for_the_cooldown(bot: MagicMock, clock: _Clock) -> None:
    bot.find_any_template.side_effect = _seen(RALLY_MEGAPHONE)
    visits: list[float] = []

    def visit() -> None:
        visits.append(clock.now)
        if len(visits) == 3:
            raise _StopLoopError

    bot._rally_visit = visit
    with pytest.raises(_StopLoopError):
        bot._auto_rally()
    assert len(visits) == 3
    assert visits[1] - visits[0] >= COOLDOWN
    assert visits[2] - visits[1] >= COOLDOWN


def test_auto_rally_closes_a_map_left_open_before_the_pinball_check(
    bot: MagicMock,
) -> None:
    order: list[str] = []
    bot.find_any_template.side_effect = [_match(RALLY_MAP_CLOSE)] + [None] * 1000
    bot.tap.side_effect = lambda *_a, **_k: order.append("tap")
    bot._open_pinball_screen.side_effect = lambda: order.append("pinball")
    bot._auto_rally()
    assert order[:2] == ["tap", "pinball"]
    assert _taps(bot)[0] == _xy(RALLY_MAP_CLOSE_POINT)


def test_auto_rally_stops_when_no_screen_is_known(
    bot: MagicMock, clock: _Clock
) -> None:
    bot._rally_visit = MagicMock()
    bot._auto_rally()
    bot._rally_visit.assert_not_called()
    assert IDLE_LIMIT <= clock.now < IDLE_LIMIT + 2 * POLL


def test_auto_rally_counts_a_common_button_as_activity(
    bot: MagicMock, clock: _Clock
) -> None:
    bot._tap_common_button.side_effect = [True, True] + [False] * 1000
    bot._auto_rally()
    assert clock.now >= IDLE_LIMIT + POLL


def test_auto_rally_waits_on_the_home_screen_without_visiting(
    bot: MagicMock, clock: _Clock
) -> None:
    # The pinball screen without a megaphone is a known screen: no visit, no stop.
    bot.find_any_template.side_effect = _seen(*rally.HOME_SCREENS)
    bot._rally_visit = MagicMock()
    bot.get_screenshot.side_effect = [np.zeros((1920, 1080, 3), np.uint8)] * 50 + [
        _StopLoopError()
    ]
    with pytest.raises(_StopLoopError):
        bot._auto_rally()
    bot._rally_visit.assert_not_called()
    assert clock.now >= 50 * POLL
