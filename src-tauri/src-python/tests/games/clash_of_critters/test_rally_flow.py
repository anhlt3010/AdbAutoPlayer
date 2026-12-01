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
    RALLY_CONFIRM_BUTTON,
    RALLY_CONFIRM_THRESHOLD,
    RALLY_JOIN_BUTTON,
    RALLY_LIST_JOIN_BUTTON,
    RALLY_LIST_TITLE,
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


def _once(*names: str):
    """A `find_any_template` that sees each of these templates once, then none."""
    left = list(names)

    def find(templates, **_kwargs):
        for name in templates:
            if name in left:
                left.remove(name)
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
    bot.find_any_template.side_effect = _once(RALLY_MAP_CLOSE)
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
    bot.get_screenshot.side_effect = [np.zeros((1920, 1080, 3), np.uint8)] * 60 + [
        _StopLoopError()
    ]
    with pytest.raises(_StopLoopError):
        bot._auto_rally()
    bot._rally_visit.assert_not_called()
    assert clock.now >= 50 * POLL


# --- review fixes ------------------------------------------------------------------


def test_visit_tries_the_next_card_when_the_first_one_only_waits(
    bot: MagicMock,
) -> None:
    first = RallyCard(400, 400, CardStatus.WAITING)
    second = RallyCard(700, 900, CardStatus.OPEN)
    bot._read_rally_cards.return_value = [first, second]
    bot.wait_for_any_template.side_effect = [
        _match(RALLY_PENDING_BUTTON),  # the first card: nothing to press
        _match(RALLY_JOIN_BUTTON, *JOIN_POINT),  # the second card: join
        _match(RALLY_PENDING_BUTTON),
        _match("pinball_tab.png"),
    ]
    bot._rally_visit()
    assert _taps(bot) == [
        _xy(HUNT_TAB_POINT),
        (400, 400),
        _xy(RALLY_BACK_POINT),
        (700, 900),
        JOIN_POINT,
        _xy(RALLY_BACK_POINT),
        _xy(RALLY_MAP_CLOSE_POINT),
    ]


def test_visit_tries_at_most_three_cards(bot: MagicMock) -> None:
    bot._read_rally_cards.return_value = [
        RallyCard(300, 300 + 300 * i, CardStatus.WAITING) for i in range(5)
    ]
    bot.wait_for_any_template.return_value = _match(RALLY_PENDING_BUTTON)
    bot._rally_visit()
    card_taps = [
        t for t in _taps(bot) if t not in (_xy(HUNT_TAB_POINT), _xy(RALLY_BACK_POINT))
    ]
    assert len(card_taps) == 3 + 1  # three cards, then the X of the map
    assert card_taps[-1] == _xy(RALLY_MAP_CLOSE_POINT)


def test_read_rally_cards_drops_cards_under_the_hud(bot: MagicMock) -> None:
    titles = [(500, 1480, 150, 80), (500, 400, 150, 80)]  # taps at y 1595 and 515
    with patch.object(rally, "find_card_titles", return_value=titles):
        cards = RallyMixin._read_rally_cards(bot)
    assert [(card.x, card.y) for card in cards] == [(575, 515)]


def test_cooldown_counts_from_the_end_of_the_visit(
    bot: MagicMock, clock: _Clock
) -> None:
    bot.find_any_template.side_effect = _seen(RALLY_MEGAPHONE)
    starts: list[float] = []
    visit_seconds = 100

    def visit() -> None:
        starts.append(clock.now)
        if len(starts) == 2:
            raise _StopLoopError
        clock.now += visit_seconds

    bot._rally_visit = visit
    with pytest.raises(_StopLoopError):
        bot._auto_rally()
    assert starts[1] - starts[0] >= visit_seconds + COOLDOWN


def test_auto_rally_leaves_a_join_screen_left_open(bot: MagicMock) -> None:
    # Stopped on "Chờ chấp thuận": back to the map, then its X, then the pinball.
    bot.find_any_template.side_effect = _once(RALLY_PENDING_BUTTON, RALLY_MAP_CLOSE)
    bot._auto_rally()
    assert _taps(bot)[:2] == [_xy(RALLY_BACK_POINT), _xy(RALLY_MAP_CLOSE_POINT)]
    bot._open_pinball_screen.assert_called()


def test_auto_rally_backs_out_of_a_join_screen_during_the_run(
    bot: MagicMock,
) -> None:
    looks = {"join_screen": 0}

    def find(templates, **_kwargs):
        if RALLY_PENDING_BUTTON in templates:
            looks["join_screen"] += 1
            # The first look is the startup one, the second is in the loop.
            if looks["join_screen"] == 2:
                return _match(RALLY_PENDING_BUTTON)
        return None

    bot.find_any_template.side_effect = find
    bot._auto_rally()
    assert _taps(bot) == [_xy(RALLY_BACK_POINT)]


def test_auto_rally_closes_a_map_that_stays_open_after_a_visit(
    bot: MagicMock, clock: _Clock
) -> None:
    state = {"megaphone": True, "map": False}

    def find(templates, **_kwargs):
        if RALLY_MEGAPHONE in templates and state["megaphone"]:
            return _match(RALLY_MEGAPHONE)
        if RALLY_MAP_CLOSE in templates and state["map"]:
            state["map"] = False  # the second X tap works
            return _match(RALLY_MAP_CLOSE)
        return None

    def visit() -> None:
        state["megaphone"] = False
        state["map"] = True  # the visit ended with the map still open

    bot.find_any_template.side_effect = find
    bot._rally_visit = visit
    bot._auto_rally()
    assert _xy(RALLY_MAP_CLOSE_POINT) in _taps(bot)


def test_auto_rally_leaves_the_camp_screen(bot: MagicMock) -> None:
    # The megaphone is only known on the pinball screen: from the camp screen (its
    # "Pinball" tab is visible) the bot goes there.
    bot.find_any_template.side_effect = _seen("pinball_tab.png")
    bot.get_screenshot.side_effect = [np.zeros((1920, 1080, 3), np.uint8)] * 3 + [
        _StopLoopError()
    ]
    with pytest.raises(_StopLoopError):
        bot._auto_rally()
    assert bot._open_pinball_screen.call_count >= 2  # at the start and in the loop


# --- list screen (many players on one tile) and the "Xác Nhận" popup -----------------


def test_visit_joins_every_row_of_the_list_then_taps_the_x(bot: MagicMock) -> None:
    bot._read_rally_cards.return_value = [CARD]
    bot.wait_for_any_template.side_effect = [
        _match(RALLY_LIST_TITLE),
        _match("pinball_tab.png"),
    ]
    rows = [
        _match(RALLY_LIST_JOIN_BUTTON, 840, 1068),
        _match(RALLY_LIST_JOIN_BUTTON, 840, 655),
    ]
    bot.find_all_template_matches = MagicMock(side_effect=[rows, rows[:1], []])
    bot.find_any_template.return_value = None  # the list title is gone after the X
    bot._rally_visit()
    assert _taps(bot) == [
        _xy(HUNT_TAB_POINT),
        (CARD.x, CARD.y),
        (840, 655),  # topmost first
        (840, 1068),
        _xy(RALLY_MAP_CLOSE_POINT),  # X of the list
        _xy(RALLY_MAP_CLOSE_POINT),  # X of the map
    ]


def test_list_does_not_press_a_button_that_stays(bot: MagicMock) -> None:
    row = [_match(RALLY_LIST_JOIN_BUTTON, 840, 655)]
    bot.find_all_template_matches = MagicMock(return_value=row)
    bot.find_any_template.return_value = None
    assert bot._join_rally_list() == (True, True)
    assert _taps(bot) == [(840, 655), _xy(RALLY_MAP_CLOSE_POINT)]


def test_list_reports_the_map_missing_when_the_title_stays(bot: MagicMock) -> None:
    bot.find_all_template_matches = MagicMock(return_value=[])
    bot.find_any_template.return_value = _match(RALLY_LIST_TITLE)
    assert bot._join_rally_list() == (False, False)


def test_auto_rally_presses_xac_nhan(bot: MagicMock, clock: _Clock) -> None:
    state = {"confirm": True}

    def find(templates, **_kwargs):
        if templates == [RALLY_CONFIRM_BUTTON] and state["confirm"]:
            state["confirm"] = False
            return _match(RALLY_CONFIRM_BUTTON, 540, 1600)
        return None

    bot.find_any_template.side_effect = find
    bot._auto_rally()
    assert (540, 1600) in _taps(bot)


def test_auto_rally_presses_xac_nhan_hidden_by_confetti(
    bot: MagicMock, clock: _Clock
) -> None:
    # rally-10: confetti covers the text, the template misses, the lime button shows.
    popup = cv2.imread(str(Path(__file__).parent / "data" / "rally-10.png"))
    screens = iter([popup])
    bot.get_screenshot.side_effect = lambda: next(
        screens, np.zeros((1920, 1080, 3), np.uint8)
    )
    bot._auto_rally()
    assert (540, 1600) in _taps(bot)


def test_auto_rally_looks_for_xac_nhan_with_a_low_threshold(
    bot: MagicMock, clock: _Clock
) -> None:
    bot._auto_rally()
    calls = [
        c
        for c in bot.find_any_template.call_args_list
        if c.args and c.args[0] == [RALLY_CONFIRM_BUTTON]
    ]
    assert calls
    assert all(c.kwargs["threshold"] == RALLY_CONFIRM_THRESHOLD for c in calls)


def test_auto_rally_presses_xac_nhan_before_looking_for_the_hunt_map(
    bot: MagicMock, clock: _Clock
) -> None:
    # The popup's bottom bar shows the map's X: that template must not be tapped.
    state = {"confirm": True}

    def find(templates, **_kwargs):
        if templates == [RALLY_CONFIRM_BUTTON] and state["confirm"]:
            state["confirm"] = False
            return _match(RALLY_CONFIRM_BUTTON, 540, 1600)
        if templates == [RALLY_MAP_CLOSE] and state["confirm"] is False:
            return None
        if templates == [RALLY_MAP_CLOSE]:
            return _match(RALLY_MAP_CLOSE)
        return None

    bot.find_any_template.side_effect = find
    bot._auto_rally()
    taps = _taps(bot)
    assert taps[0] == (540, 1600)
    assert (RALLY_MAP_CLOSE_POINT.x, RALLY_MAP_CLOSE_POINT.y) not in taps


def test_auto_rally_presses_mo_them_nhom_after_the_popup(
    bot: MagicMock, clock: _Clock
) -> None:
    # rally-11: the reward screen after "Xác Nhận"; its text template does not match.
    reveal = cv2.imread(str(Path(__file__).parent / "data" / "rally-11.png"))
    screens = iter([reveal])
    bot.get_screenshot.side_effect = lambda: next(
        screens, np.zeros((1920, 1080, 3), np.uint8)
    )
    bot._auto_rally()
    assert (540, 1710) in _taps(bot)


def test_visit_waits_for_the_cards_of_a_map_that_is_still_loading(
    bot: MagicMock, clock: _Clock
) -> None:
    # The first looks find no card; the card shows 1.5 s after the X: no swipe.
    bot._read_rally_cards.side_effect = lambda: [CARD] if clock.now >= 1.5 else []
    bot._scroll_map = MagicMock()
    bot.settings = _settings(max_scroll_steps=8)
    bot.wait_for_any_template.side_effect = [
        _match(RALLY_JOIN_BUTTON, *JOIN_POINT),
        _match(RALLY_PENDING_BUTTON),
        _match("pinball_tab.png"),
    ]
    bot._rally_visit()
    bot._scroll_map.assert_not_called()
    assert (CARD.x, CARD.y) in _taps(bot)


def test_visit_swipes_after_the_wait_when_no_card_ever_shows(
    bot: MagicMock, clock: _Clock
) -> None:
    bot._read_rally_cards.return_value = []
    bot._scroll_map = MagicMock()
    bot.settings = _settings(max_scroll_steps=2)
    bot._rally_visit()
    assert bot._scroll_map.call_count == 2
    assert clock.now >= rally._MAP_LOOK_SECONDS
