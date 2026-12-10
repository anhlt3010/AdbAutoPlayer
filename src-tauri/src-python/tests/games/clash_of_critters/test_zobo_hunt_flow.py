"""Tests for the arena choice and the room flow of the Zobo Hunt."""

import itertools
from collections.abc import Callable, Iterator
from types import SimpleNamespace
from unittest.mock import MagicMock, PropertyMock, call, patch

import pytest
from adb_auto_player.games.clash_of_critters import zobo_hunt
from adb_auto_player.games.clash_of_critters.main import ClashOfCritters
from adb_auto_player.games.clash_of_critters.settings import Settings
from adb_auto_player.games.clash_of_critters.zobo_hunt import ZoboHuntMixin
from adb_auto_player.games.clash_of_critters.zobo_room.state import RoomState
from adb_auto_player.registries import COMMAND_REGISTRY

TWO_PAGES = 2
ENDLESS_PAGES = 100


class _Bot(ZoboHuntMixin):
    """Throwaway game with the device methods replaced by mocks."""

    settings = None  # satisfies the abstract property of `Game`


class _Arena:
    """Arena pages (title shown, start shown) and the arrows that move over them."""

    def __init__(self, pages: list[tuple[bool, bool]], index: int = 0) -> None:
        self.pages = pages
        self.index = index
        self.next_taps = 0
        self.prev_taps = 0

    def find(self, templates: list[str], **_: object) -> SimpleNamespace | None:
        name = templates[0]
        title, start = self.pages[self.index]
        shown = {
            zobo_hunt.ZOBO_HUNT_TITLE_VIENZOBO: title,
            zobo_hunt.ZOBO_HUNT_START_BUTTON: start,
            zobo_hunt.ZOBO_HUNT_ARENA_NEXT: self.index < len(self.pages) - 1,
            zobo_hunt.ZOBO_HUNT_ARENA_PREV: self.index > 0,
        }[name]
        return SimpleNamespace(template=name) if shown else None

    def tap(self, match: SimpleNamespace, **_: object) -> None:
        if match.template == zobo_hunt.ZOBO_HUNT_ARENA_NEXT:
            self.index += 1
            self.next_taps += 1
        elif match.template == zobo_hunt.ZOBO_HUNT_ARENA_PREV:
            self.index -= 1
            self.prev_taps += 1
        else:
            raise AssertionError(f"unexpected tap on {match.template}")


def _bot(arena: _Arena) -> _Bot:
    game = object.__new__(_Bot)
    game.find_any_template = MagicMock(side_effect=arena.find)
    game.tap = MagicMock(side_effect=arena.tap)
    return game


@pytest.fixture(autouse=True)
def no_sleep() -> Iterator[MagicMock]:
    """Never really sleep; expose the patched sleep to tests."""
    with patch.object(zobo_hunt, "sleep") as sleep:
        yield sleep


def test_already_on_vienzobo_taps_nothing() -> None:
    arena = _Arena([(True, True), (False, True)])
    bot = _bot(arena)

    assert bot._choose_zobo_arena() is True
    bot.tap.assert_not_called()


def test_vienzobo_two_pages_ahead_taps_next_twice(no_sleep: MagicMock) -> None:
    arena = _Arena([(False, True), (False, True), (True, True)])
    bot = _bot(arena)

    assert bot._choose_zobo_arena() is True
    assert arena.next_taps == TWO_PAGES
    assert arena.prev_taps == 0
    assert arena.index == TWO_PAGES
    assert no_sleep.call_count == TWO_PAGES
    no_sleep.assert_called_with(zobo_hunt._PAGE_SETTLE_SECONDS)


def test_locked_vienzobo_falls_back_to_the_last_page_then_prev() -> None:
    # Vienzobo (page 1) has no start button; the last page has none either, the one
    # before it has.
    arena = _Arena(
        [(False, False), (True, False), (False, False), (False, True), (False, False)]
    )
    bot = _bot(arena)

    assert bot._choose_zobo_arena() is True
    assert arena.index == 3
    assert arena.next_taps == 4
    assert arena.prev_taps == 1


def test_no_page_with_a_start_button_returns_false() -> None:
    arena = _Arena([(False, False), (True, False), (False, False)])
    bot = _bot(arena)

    assert bot._choose_zobo_arena() is False
    assert arena.index == 0


def test_never_more_than_max_pages_taps_per_direction() -> None:
    arena = _Arena([(False, False)] * ENDLESS_PAGES)
    bot = _bot(arena)

    assert bot._choose_zobo_arena() is False
    assert arena.next_taps <= zobo_hunt._MAX_ARENA_PAGES * 2
    assert arena.prev_taps <= zobo_hunt._MAX_ARENA_PAGES


# --- One room: enter, play, leave ----------------------------------------------

START_TIME = 100.0
ARENA = 8
BOSS_TID = 2008
OTHER_TID = 2001
ROOM_ID = "30:627:8:5:2740"
ROOM_OPEN_TIMEOUT = 15
START_STEP_COUNT = 60
LEAVE_SLEEP = 2
LEAVE_ATTEMPTS = 5
THIRD_CHECK = 3
STALE_LOOPS = 35  # 7 s, below the 8 s ready timeout
FRESH_NOT_READY_LOOPS = 3
TEN_SECONDS = 10
MAX_LATEST_CALLS = 1000


class _Clock:
    """Fake monotonic clock that only moves when the bot sleeps or holds."""

    def __init__(self) -> None:
        self.t = START_TIME
        self.sleeps: list[float] = []
        self.events: list[str] = []

    def monotonic(self) -> float:
        return self.t

    def sleep(self, seconds: float) -> None:
        self.sleeps.append(seconds)
        self.events.append("sleep")
        self.t += seconds


@pytest.fixture
def clock() -> Iterator[_Clock]:
    """Patch ``monotonic`` and ``sleep`` of the flow with a controllable clock."""
    fake = _Clock()
    with (
        patch.object(zobo_hunt, "monotonic", side_effect=fake.monotonic),
        patch.object(zobo_hunt, "sleep", side_effect=fake.sleep),
    ):
        yield fake


Script = list[RoomState | Callable[[], RoomState | None] | None]


class FakeWatcher:
    """Watcher whose ``latest()`` and ``has_reported`` are scripted per call."""

    def __init__(
        self,
        states: Script | None = None,
        *,
        error: Exception | None = None,
        reported: list[bool] | None = None,
        max_latest_calls: int = MAX_LATEST_CALLS,
        error_counts: list[int] | None = None,
    ) -> None:
        self._max_latest_calls = max_latest_calls
        self._error_counts = error_counts
        self._states: Script = states if states is not None else [None]
        self.last_error = error
        self._reported = reported if reported is not None else [True]
        self.latest_calls = 0
        self.reported_calls = 0

    def latest(self) -> RoomState | None:
        if self.latest_calls >= self._max_latest_calls:
            raise AssertionError("the room loop never ended (hang)")
        item = self._states[min(self.latest_calls, len(self._states) - 1)]
        self.latest_calls += 1
        return item() if callable(item) else item

    @property
    def error_count(self) -> int:
        """Failed reads in a row: scripted per ``latest()`` call, else from error."""
        if self._error_counts is not None:
            index = min(max(self.latest_calls - 1, 0), len(self._error_counts) - 1)
            return self._error_counts[index]
        return zobo_hunt._MAX_TRANSIENT_ERRORS if self.last_error is not None else 0

    @property
    def has_reported(self) -> bool:
        value = self._reported[min(self.reported_calls, len(self._reported) - 1)]
        self.reported_calls += 1
        return value


def _at(clock: _Clock, *units: int) -> Callable[[], RoomState]:
    """A state read right now holding the given units."""
    return lambda: RoomState(ARENA, ROOM_ID, units, clock.t)


def _flow_bot(clock: _Clock, shown: set[str] | None = None) -> _Bot:
    """Bot whose screen shows the templates in ``shown`` (arena X by default)."""
    game = object.__new__(_Bot)
    game.shown = {zobo_hunt.ZOBO_HUNT_ARENA_CLOSE} if shown is None else shown
    game.find_any_template = MagicMock(
        side_effect=lambda templates, **_: (
            SimpleNamespace(template=templates[0])
            if templates[0] in game.shown
            else None
        )
    )
    game.tap = MagicMock(side_effect=lambda *_a, **_k: clock.events.append("tap"))
    game.hold = MagicMock(
        side_effect=lambda *_a, duration, **_k: setattr(clock, "t", clock.t + duration)
    )
    game.wait_for_template = MagicMock(
        side_effect=lambda template, **_: SimpleNamespace(template=template)
    )
    game._tap_common_button = MagicMock(return_value=False)
    game.get_settings = MagicMock(return_value=Settings())
    return game


RAGE_XY = (zobo_hunt._RAGE_POINT.x, zobo_hunt._RAGE_POINT.y)
LOCK_XY = (zobo_hunt._TARGET_LOCK_POINT.x, zobo_hunt._TARGET_LOCK_POINT.y)
BLIND_BUFFS = [RAGE_XY, LOCK_XY]


def _tapped(bot: _Bot) -> list[str | tuple[int, int]]:
    """Template name of each tap on a match, ``(x, y)`` of each tap on a point."""
    return [
        getattr(c.args[0], "template", None) or (c.args[0].x, c.args[0].y)
        for c in bot.tap.call_args_list
    ]


def test_no_hold_and_no_buff_before_a_top_boss_is_read(clock: _Clock) -> None:
    bot = _flow_bot(
        clock,
        {
            zobo_hunt.ZOBO_HUNT_ARENA_CLOSE,
            zobo_hunt.ZOBO_HUNT_RAGE_BUTTON,
            zobo_hunt.ZOBO_HUNT_TARGET_LOCK_BUTTON,
        },
    )
    watcher = FakeWatcher([_at(clock, OTHER_TID)])

    outcome = bot._play_zobo_room(watcher, clock.t)

    bot.hold.assert_not_called()
    bot.tap.assert_not_called()
    assert outcome.reason == "no top boss"
    assert outcome.had_boss is False
    assert outcome.unreadable is False
    assert outcome.arena == ARENA


def test_boss_present_presses_ready_buffs_then_holds_with_setting(
    clock: _Clock,
) -> None:
    bot = _flow_bot(
        clock,
        {
            zobo_hunt.ZOBO_HUNT_ARENA_CLOSE,
            zobo_hunt.ZOBO_HUNT_RAGE_BUTTON,
            zobo_hunt.ZOBO_HUNT_TARGET_LOCK_BUTTON,
        },
    )
    watcher = FakeWatcher([_at(clock, BOSS_TID), _at(clock, OTHER_TID)])

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert _tapped(bot) == BLIND_BUFFS
    hold_seconds = bot.get_settings().zobo_hunt.hold_seconds
    bot.hold.assert_called_once_with(
        zobo_hunt._ZOBO_HUNT_HOLD_POINT, duration=hold_seconds, log=False
    )
    assert outcome.had_boss is True
    bot._tap_common_button.assert_not_called()


def test_running_buffs_are_not_tapped(clock: _Clock) -> None:
    bot = _flow_bot(clock)  # buff labels absent: both buffs show a countdown
    watcher = FakeWatcher(
        [_at(clock, BOSS_TID), _at(clock, BOSS_TID), _at(clock, OTHER_TID)]
    )

    bot._play_zobo_room(watcher, clock.t)

    assert _tapped(bot) == BLIND_BUFFS  # only the blind taps of the first pass
    assert bot.hold.call_count == TWO_PAGES


def test_boss_gone_leaves_at_once(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher(
        [_at(clock, BOSS_TID), _at(clock, BOSS_TID), _at(clock, OTHER_TID)]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.had_boss is True
    assert outcome.reason == "boss gone"
    assert outcome.unreadable is False
    assert bot.hold.call_count == TWO_PAGES  # two holds, then the boss is gone
    bot._tap_common_button.assert_not_called()  # none between holds


def test_unreadable_state_leaves_and_flags_outcome(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher([None], error=RuntimeError("memory gone"))

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.unreadable is True
    assert outcome.had_boss is False
    assert outcome.reason == "memory unreadable"
    bot.hold.assert_not_called()


def test_first_room_waits_for_the_player_and_later_rooms_do_not(
    clock: _Clock,
) -> None:
    bot = _flow_bot(clock)
    entered = bot._enter_zobo_room(FakeWatcher(), first=False)
    assert clock.sleeps == []
    assert entered == START_TIME

    entered = bot._enter_zobo_room(FakeWatcher(), first=True)
    assert clock.sleeps == [zobo_hunt._START_SCREEN_WAIT_SECONDS]
    assert entered == START_TIME + zobo_hunt._START_SCREEN_WAIT_SECONDS
    assert _tapped(bot) == [zobo_hunt.ZOBO_HUNT_START_BUTTON] * 2
    assert bot.wait_for_template.call_args_list[-1] == call(
        zobo_hunt.ZOBO_HUNT_ARENA_CLOSE,
        timeout=ROOM_OPEN_TIMEOUT,
        timeout_message="Zobo Hunt room did not open.",
    )


def test_start_is_not_pressed_before_the_watcher_reported(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher(reported=[False, False, True])

    entered = bot._enter_zobo_room(watcher, first=False)

    assert clock.events == ["sleep", "sleep", "tap"]
    assert clock.sleeps == [zobo_hunt._START_WAIT_STEP_SECONDS] * 2
    assert entered == START_TIME + 2 * zobo_hunt._START_WAIT_STEP_SECONDS


def test_start_is_pressed_after_at_most_sixty_seconds_without_a_report(
    clock: _Clock,
) -> None:
    bot = _flow_bot(clock)

    bot._enter_zobo_room(FakeWatcher(reported=[False]), first=False)

    assert len(clock.sleeps) == START_STEP_COUNT
    assert clock.events[-1] == "tap"


def test_room_not_ready_within_timeout_is_unreadable(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher([lambda: RoomState(ARENA, ROOM_ID, (), clock.t)])

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.unreadable is True
    assert outcome.reason == "room never became ready"
    assert outcome.seconds > bot.get_settings().zobo_hunt.room_ready_timeout_seconds
    bot.hold.assert_not_called()
    bot._tap_common_button.assert_called()  # waiting checks the common buttons


def test_stale_states_do_not_start_the_ready_timeout(clock: _Clock) -> None:
    # A state read before the room was entered is ignored: the not-ready clock must
    # start at the first fresh state, not at the stale one.
    bot = _flow_bot(clock)
    stale = RoomState(ARENA, ROOM_ID, (), START_TIME - 1)
    watcher = FakeWatcher(
        [
            *[stale] * STALE_LOOPS,
            *[lambda: RoomState(ARENA, ROOM_ID, (), clock.t)] * FRESH_NOT_READY_LOOPS,
            _at(clock, BOSS_TID),
            _at(clock, OTHER_TID),
        ]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "boss gone"
    assert outcome.had_boss is True
    assert outcome.unreadable is False


def test_arena_x_missing_ten_seconds_returns_room_closed(clock: _Clock) -> None:
    bot = _flow_bot(clock, set())  # the X never shows; the boss is read and shot
    watcher = FakeWatcher([_at(clock, BOSS_TID)])

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "room closed"
    assert outcome.unreadable is False
    assert outcome.had_boss is True
    assert outcome.seconds >= TEN_SECONDS
    assert bot.hold.called


POLLS_PER_ATTEMPT = 7  # 0.3 s steps up to 2 s
SECOND_ATTEMPT_CHECK = POLLS_PER_ATTEMPT + 3


def test_leave_retries_x_until_start_screen_then_true(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    checks = {"n": 0}

    def find(templates: list[str], **_: object) -> SimpleNamespace | None:
        name = templates[0]
        if name == zobo_hunt.ZOBO_HUNT_START_BUTTON:
            checks["n"] += 1
            if checks["n"] < SECOND_ATTEMPT_CHECK:
                return None
        return SimpleNamespace(template=name)

    bot.find_any_template = MagicMock(side_effect=find)

    assert bot._leave_zobo_room() is True
    assert _tapped(bot) == [zobo_hunt.ZOBO_HUNT_ARENA_CLOSE] * TWO_PAGES
    assert clock.sleeps == [zobo_hunt._LEAVE_POLL_SECONDS] * SECOND_ATTEMPT_CHECK


def test_leave_returns_false_after_five_attempts(clock: _Clock) -> None:
    bot = _flow_bot(clock)  # the start button never shows

    assert bot._leave_zobo_room() is False
    assert _tapped(bot) == [zobo_hunt.ZOBO_HUNT_ARENA_CLOSE] * LEAVE_ATTEMPTS
    assert len(clock.sleeps) == LEAVE_ATTEMPTS * POLLS_PER_ATTEMPT
    assert sum(clock.sleeps) >= LEAVE_ATTEMPTS * LEAVE_SLEEP


def test_leave_returns_as_soon_as_the_start_button_shows(clock: _Clock) -> None:
    bot = _flow_bot(clock, {zobo_hunt.ZOBO_HUNT_START_BUTTON})

    assert bot._leave_zobo_room() is True
    assert clock.sleeps == [zobo_hunt._LEAVE_POLL_SECONDS]  # no 2 s blind sleep
    bot.tap.assert_not_called()  # the arena X was not on screen


@pytest.mark.parametrize(
    "script",
    [
        [RoomState(ARENA, ROOM_ID, (BOSS_TID,), START_TIME - 1)],  # stale only
        [None],  # no state at all
    ],
    ids=["stale-only", "no-state"],
)
def test_no_fresh_read_within_timeout_is_unreadable(
    clock: _Clock, script: Script
) -> None:
    bot = _flow_bot(clock)  # arena X stays on screen, watcher has no error
    watcher = FakeWatcher(script)

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "no fresh read"
    assert outcome.unreadable is True
    assert outcome.had_boss is False
    assert outcome.seconds > bot.get_settings().zobo_hunt.room_ready_timeout_seconds
    bot.hold.assert_not_called()


# --- The room loop ---------------------------------------------------------------

THREE_ROOMS = 3
SIX_ROOMS = 6
ONE_ROOM = 1
TWO_ERRORS = 2
ROOM_SECONDS = 12.5


def _outcome(
    *,
    unreadable: bool = False,
    had_boss: bool = True,
    reason: str = "boss gone",
    shots: int | None = None,
    room_id: str | None = None,
    buff_delay: float | None = None,
) -> zobo_hunt.RoomOutcome:
    return zobo_hunt.RoomOutcome(
        ARENA, had_boss, unreadable, reason, ROOM_SECONDS, shots, room_id, buff_delay
    )


class _Hunt:
    """A bot of the loop with its collaborators faked, and what they saw."""

    def __init__(
        self,
        outcomes: list[zobo_hunt.RoomOutcome | Exception],
        *,
        choose: list[bool],
        leave: list[bool] | None = None,
        in_arena: bool = False,
    ) -> None:
        self.watcher = MagicMock()
        self.watcher.last_error = None
        self.reader = MagicMock()
        self.reader.environment.return_value = "game 0.53.1 (verified), abi x86_64"
        game = object.__new__(_Bot)
        game.open_eyes = MagicMock()
        self.device = MagicMock()
        game.find_any_template = MagicMock(
            return_value=(
                SimpleNamespace(template=zobo_hunt.ZOBO_HUNT_ARENA_CLOSE)
                if in_arena
                else None
            )
        )
        game._open_zobo_hunt_event = MagicMock()
        game._choose_zobo_arena = MagicMock(side_effect=choose)
        game._enter_zobo_room = MagicMock(return_value=START_TIME)
        game._play_zobo_room = MagicMock(side_effect=outcomes)
        game._leave_zobo_room = MagicMock(
            side_effect=leave if leave is not None else [True] * 50
        )
        self.bot = game
        self.shell = MagicMock()
        self.made: tuple[str, str] | None = None

    def make_shell(self, adb_path: str, serial: str, *, fallback, **_: object):
        """Stand-in of ``make_shell``: a mock that answers through the fallback."""
        self.made = (adb_path, serial)
        self.shell.side_effect = fallback
        return self.shell


@pytest.fixture
def run_hunt(
    caplog: pytest.LogCaptureFixture,
) -> Iterator[Callable[[_Hunt], _Hunt]]:
    """Run ``_zobo_hunt`` of a ``_Hunt`` with the reader and watcher classes faked."""

    def run(hunt: _Hunt) -> _Hunt:
        with (
            patch.object(_Bot, "device", new_callable=PropertyMock) as device,
            patch.object(
                zobo_hunt, "TrapRoomReader", return_value=hunt.reader
            ) as reader_cls,
            patch.object(zobo_hunt, "RoomWatcher", return_value=hunt.watcher),
            patch.object(zobo_hunt, "_adb_executable", return_value="adb"),
            patch.object(zobo_hunt, "make_shell", side_effect=hunt.make_shell),
        ):
            device.return_value = hunt.device
            caplog.set_level("INFO")
            hunt.bot._zobo_hunt()
            # The shell given to the reader goes through the profile's device.
            reader_cls.call_args.args[0]("probe")
        return hunt

    yield run


def _messages(caplog: pytest.LogCaptureFixture, level: str) -> list[str]:
    return [r.getMessage() for r in caplog.records if r.levelname == level]


def test_three_unreadable_rooms_in_a_row_stop_the_run(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt(
        [_outcome(unreadable=True, had_boss=False, reason="read error")] * 5,
        choose=[True] * 5,
    )
    hunt.watcher.last_error = RuntimeError("su: not allowed")

    run_hunt(hunt)

    assert hunt.bot._play_zobo_room.call_count == THREE_ROOMS
    errors = _messages(caplog, "ERROR")
    assert len(errors) == 1
    assert "KernelSU > Superuser > Shell" in errors[0]
    assert "su: not allowed" in errors[0]
    hunt.watcher.stop.assert_called_once()
    assert _messages(caplog, "INFO")[-1] == (
        "Zobo Hunt: 3 phòng, 0 phòng có boss, 3 phòng không đọc được."
    )


def test_third_unreadable_room_that_cannot_be_left_logs_both_errors(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    bad = _outcome(unreadable=True, had_boss=False, reason="read error")
    hunt = _Hunt([bad] * 5, choose=[True] * 5, leave=[True, True, False])

    run_hunt(hunt)

    assert hunt.bot._play_zobo_room.call_count == THREE_ROOMS
    errors = _messages(caplog, "ERROR")
    assert len(errors) == TWO_ERRORS
    assert "KernelSU > Superuser > Shell" in errors[0]
    assert "start screen" in errors[1]
    hunt.watcher.stop.assert_called_once()


def test_unreadable_stop_without_a_watcher_error_has_no_none_in_the_text(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    bad = _outcome(unreadable=True, had_boss=False, reason="no fresh read")
    hunt = _Hunt([bad] * 5, choose=[True] * 5)
    hunt.watcher.last_error = None

    run_hunt(hunt)

    error = _messages(caplog, "ERROR")[0]
    assert "None" not in error
    assert "KernelSU > Superuser > Shell" in error


def test_a_readable_room_resets_the_unreadable_counter(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    bad = _outcome(unreadable=True, had_boss=False, reason="read error")
    good = _outcome()
    hunt = _Hunt(
        [bad, bad, good, bad, bad, good],
        choose=[True] * SIX_ROOMS + [False],
    )

    run_hunt(hunt)

    # Never three bad rooms in a row: only the arena choice ended the run.
    assert hunt.bot._play_zobo_room.call_count == SIX_ROOMS
    errors = _messages(caplog, "ERROR")
    assert not any("KernelSU" in e for e in errors)
    assert _messages(caplog, "INFO")[-1] == (
        "Zobo Hunt: 6 phòng, 2 phòng có boss, 4 phòng không đọc được."
    )


def test_leave_failure_stops_the_run_with_an_error_log(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt([_outcome()] * 5, choose=[True] * 5, leave=[False])

    run_hunt(hunt)

    assert hunt.bot._play_zobo_room.call_count == ONE_ROOM
    assert hunt.bot._enter_zobo_room.call_count == ONE_ROOM
    assert _messages(caplog, "ERROR") == [
        "Zobo Hunt: the X did not lead back to the start screen, stopping."
    ]
    hunt.watcher.stop.assert_called_once()
    assert _messages(caplog, "INFO")[-1].startswith("Zobo Hunt: 1 phòng")


def test_arena_choice_failure_stops_the_run(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt([_outcome()], choose=[False])

    run_hunt(hunt)

    hunt.bot._enter_zobo_room.assert_not_called()
    hunt.bot._play_zobo_room.assert_not_called()
    errors = _messages(caplog, "ERROR")
    assert len(errors) == 1
    assert "arena" in errors[0]
    hunt.watcher.stop.assert_called_once()
    assert _messages(caplog, "INFO")[-1] == (
        "Zobo Hunt: 0 phòng, 0 phòng có boss, 0 phòng không đọc được."
    )


def test_already_in_arena_skips_opening_the_event(
    run_hunt: Callable[[_Hunt], _Hunt], clock: _Clock
) -> None:
    hunt = _Hunt([_outcome()], choose=[False], in_arena=True)

    run_hunt(hunt)

    hunt.bot._open_zobo_hunt_event.assert_not_called()
    # The room on screen is played as it is, entered "now", without pressing start.
    hunt.bot._play_zobo_room.assert_called_once_with(
        hunt.watcher, START_TIME, previous_room_id=None
    )
    hunt.bot._enter_zobo_room.assert_not_called()
    hunt.bot._leave_zobo_room.assert_called_once()


def test_reader_shells_out_through_the_profile_device(
    run_hunt: Callable[[_Hunt], _Hunt],
) -> None:
    hunt = _Hunt([], choose=[False])

    run_hunt(hunt)

    hunt.device.d.shell.assert_called_once_with("probe", encoding=None)


def test_event_is_opened_when_the_arena_is_not_on_screen(
    run_hunt: Callable[[_Hunt], _Hunt],
) -> None:
    hunt = _Hunt([], choose=[False])

    run_hunt(hunt)

    hunt.bot._open_zobo_hunt_event.assert_called_once()
    hunt.bot.open_eyes.assert_called_once_with(device_streaming=False)
    hunt.watcher.start.assert_called_once()
    hunt.reader.environment.assert_called_once()


def test_loop_enters_a_new_room_after_leaving_and_only_the_first_waits(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt(
        [_outcome(had_boss=False, reason="no boss")] * THREE_ROOMS,
        choose=[True] * THREE_ROOMS + [False],
    )

    run_hunt(hunt)

    firsts = [c.kwargs["first"] for c in hunt.bot._enter_zobo_room.call_args_list]
    assert firsts == [True, False, False]
    assert hunt.bot._leave_zobo_room.call_count == THREE_ROOMS
    infos = _messages(caplog, "INFO")
    room_lines = [m for m in infos if m.startswith("Zobo Hunt room")]
    assert len(room_lines) == THREE_ROOMS
    assert "arena 8" in room_lines[0]
    assert "12.5" in room_lines[0]
    assert "no boss" in room_lines[0]


def test_watcher_is_stopped_even_when_a_step_raises(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt([_outcome(), RuntimeError("boom")], choose=[True] * 5)

    with pytest.raises(RuntimeError, match="boom"):
        run_hunt(hunt)

    hunt.watcher.stop.assert_called_once()
    assert _messages(caplog, "INFO")[-1] == (
        "Zobo Hunt: 1 phòng, 1 phòng có boss, 0 phòng không đọc được."
    )


def test_summary_text() -> None:
    assert (
        zobo_hunt.format_zobo_summary(5, 2, 1)
        == "Zobo Hunt: 5 phòng, 2 phòng có boss, 1 phòng không đọc được."
    )


def test_zobo_hunt_command_is_registered_in_events_category() -> None:
    command = COMMAND_REGISTRY["clash_of_critters"]["clash_of_critters.zobo_hunt"]
    assert command.menu_item is not None
    assert command.menu_item.label == "Săn Bắn Zobo"
    assert command.menu_item.category == "Events"


def test_zobo_hunt_command_runs_the_room_loop() -> None:
    game = object.__new__(ClashOfCritters)
    game._zobo_hunt = MagicMock()
    game.zobo_hunt()
    game._zobo_hunt.assert_called_once_with()


def test_the_game_supplies_the_common_button_tap_not_the_mixin() -> None:
    assert issubclass(ClashOfCritters, ZoboHuntMixin)
    assert "_tap_common_button" in vars(ClashOfCritters)
    assert "_tap_common_button" not in vars(ZoboHuntMixin)


# --- Shot limit per room -----------------------------------------------------------

SIX_SHOTS = 6
NO_BOSS_TID = 1104
THREE_SHOTS = 3
ARENA_8_COST = 200


def _shot(
    clock: _Clock, arena: int, bullets: int | None, *units: int
) -> Callable[[], RoomState]:
    """A state read now in a room of ``arena`` with a balance of ``bullets``."""
    room_id = f"30:627:{arena}:5:2740"
    tids = units or (2000 + min(arena, 8),)
    return lambda: RoomState(arena, room_id, tids, clock.t, bullets)


def _balances(clock: _Clock, arena: int, balances: list[int]) -> Script:
    return [_shot(clock, arena, balance) for balance in balances]


def test_six_shots_with_the_boss_alive_leave_with_reason_shot_limit(
    clock: _Clock,
) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher(_balances(clock, 1, [100, 97, 94, 94]))

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "shot limit"
    assert outcome.shots == SIX_SHOTS
    assert outcome.had_boss is True
    assert outcome.unreadable is False
    assert outcome.arena == 1
    assert bot.hold.call_count == TWO_PAGES  # no hold after the sixth shot
    assert watcher.latest_calls == THREE_SHOTS


def test_shot_limit_follows_the_setting(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    bot.get_settings.return_value.zobo_hunt.max_shots_per_room = THREE_SHOTS
    watcher = FakeWatcher(_balances(clock, 1, [100, 98, 97, 90]))

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "shot limit"
    assert outcome.shots == THREE_SHOTS
    assert bot.hold.call_count == TWO_PAGES


def test_shot_limit_uses_the_arena_cost(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher(
        [
            _shot(clock, ARENA, 10000),
            _shot(clock, ARENA, 10000 - 1199),
            _shot(clock, ARENA, 10000 - 1200),
        ]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "shot limit"
    assert outcome.shots == SIX_SHOTS
    assert bot.hold.call_count == TWO_PAGES  # 1199 bullets are 5 shots: keep going

    bot = _flow_bot(clock)
    watcher = FakeWatcher(
        [
            _shot(clock, ARENA, 10000),
            _shot(clock, ARENA, 10000 - 1199),
            _shot(clock, ARENA, 10000 - 1199, NO_BOSS_TID),
        ]
    )
    outcome = bot._play_zobo_room(watcher, clock.t)
    assert outcome.reason == "boss gone"
    assert outcome.shots == SIX_SHOTS - 1
    assert ARENA_8_COST * (SIX_SHOTS - 1) <= 1199 < ARENA_8_COST * SIX_SHOTS


def test_fewer_shots_keep_fighting(clock: _Clock) -> None:
    bot = _flow_bot(
        clock,
        {zobo_hunt.ZOBO_HUNT_ARENA_CLOSE, zobo_hunt.ZOBO_HUNT_RAGE_BUTTON},
    )
    watcher = FakeWatcher(
        [
            _shot(clock, 1, 100),
            _shot(clock, 1, 95),
            _shot(clock, 1, 95, NO_BOSS_TID),
        ]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.reason == "boss gone"
    assert outcome.shots == SIX_SHOTS - 1
    assert bot.hold.call_count == TWO_PAGES
    assert _tapped(bot) == [*BLIND_BUFFS, zobo_hunt.ZOBO_HUNT_RAGE_BUTTON]


def test_unreadable_balance_never_limits_and_warns_once_per_run(
    clock: _Clock, caplog: pytest.LogCaptureFixture
) -> None:
    caplog.set_level("INFO")
    bot = _flow_bot(clock)
    outcomes = []
    for _ in range(TWO_PAGES):
        watcher = FakeWatcher(
            [_shot(clock, 1, None)] * 20 + [_shot(clock, 1, None, NO_BOSS_TID)]
        )
        outcomes.append(bot._play_zobo_room(watcher, clock.t))

    assert [o.reason for o in outcomes] == ["boss gone"] * TWO_PAGES
    assert [o.shots for o in outcomes] == [None, None]
    assert _messages(caplog, "WARNING") == ["bullet balance unreadable: shot limit off"]


def test_shot_limit_room_is_left_and_a_new_room_entered(
    run_hunt: Callable[[_Hunt], _Hunt], caplog: pytest.LogCaptureFixture
) -> None:
    hunt = _Hunt(
        [
            _outcome(reason="shot limit", shots=SIX_SHOTS),
            _outcome(reason="shot limit", shots=SIX_SHOTS + 1),
            _outcome(had_boss=False, reason="no boss"),
        ],
        choose=[True] * THREE_ROOMS + [False],
    )

    run_hunt(hunt)

    assert hunt.bot._play_zobo_room.call_count == THREE_ROOMS
    assert hunt.bot._leave_zobo_room.call_count == THREE_ROOMS
    assert hunt.bot._enter_zobo_room.call_count == THREE_ROOMS
    # Only the final arena choice ends the run: no room was unreadable.
    assert _messages(caplog, "ERROR") == [
        "Zobo Hunt: no arena can be started, stopping."
    ]
    infos = _messages(caplog, "INFO")
    room_lines = [m for m in infos if m.startswith("Zobo Hunt room")]
    assert room_lines[0].endswith("shot limit, shots 6.")
    assert room_lines[1].endswith("shot limit, shots 7.")
    assert "shots" not in room_lines[2]
    assert infos[-1] == "Zobo Hunt: 3 phòng, 2 phòng có boss, 0 phòng không đọc được."


def test_the_shell_is_closed_when_the_run_ends(
    run_hunt: Callable[[_Hunt], _Hunt],
) -> None:
    hunt = _Hunt([_outcome()], choose=[True, False])

    run_hunt(hunt)

    assert hunt.made is not None
    assert hunt.made[0] == "adb"
    hunt.shell.close.assert_called_once()


def test_the_shell_is_closed_even_when_a_step_raises(
    run_hunt: Callable[[_Hunt], _Hunt],
) -> None:
    hunt = _Hunt([RuntimeError("boom")], choose=[True])

    with pytest.raises(RuntimeError, match="boom"):
        run_hunt(hunt)

    hunt.shell.close.assert_called_once()


def test_without_an_adb_path_the_per_call_shell_is_used() -> None:
    game = object.__new__(_Bot)
    device = MagicMock()
    with (
        patch.object(_Bot, "device", new_callable=PropertyMock, return_value=device),
        patch.object(zobo_hunt, "_adb_executable", side_effect=RuntimeError("no adb")),
    ):
        shell = game._zobo_shell()
        shell("probe")

    device.d.shell.assert_called_once_with("probe", encoding=None)


# --- Fast scan: transient errors and a settling unit list ---------------------------

LIST_18 = 18
LIST_42 = 42
LIST_48 = 48
SETTLE_MIN = 2.0
SETTLE_MAX = 2.5


def _crowd(count: int, *extra: int) -> tuple[int, ...]:
    return (*range(3000, 3000 + count), *extra)


def test_one_transient_read_error_does_not_make_the_room_unreadable(
    clock: _Clock,
) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher(
        [None, _at(clock, BOSS_TID), _at(clock, OTHER_TID)], error_counts=[1, 0, 0]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.unreadable is False
    assert outcome.had_boss is True
    assert outcome.reason == "boss gone"


def test_three_consecutive_errors_make_the_room_unreadable(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    watcher = FakeWatcher([None], error_counts=[zobo_hunt._MAX_TRANSIENT_ERRORS])

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.unreadable is True
    assert outcome.reason == "memory unreadable"


def test_boss_arriving_after_the_first_scan_is_fought(clock: _Clock) -> None:
    bot = _flow_bot(
        clock, {zobo_hunt.ZOBO_HUNT_ARENA_CLOSE, zobo_hunt.ZOBO_HUNT_RAGE_BUTTON}
    )
    watcher = FakeWatcher(
        [
            _at(clock, *_crowd(LIST_18)),
            _at(clock, *_crowd(LIST_42)),
            _at(clock, *_crowd(LIST_48, BOSS_TID)),
            _at(clock, *_crowd(LIST_48)),
        ]
    )

    outcome = bot._play_zobo_room(watcher, clock.t)

    assert outcome.had_boss is True
    assert outcome.reason == "boss gone"  # never "no top boss"
    assert _tapped(bot) == BLIND_BUFFS
    bot.hold.assert_called_once()


def test_stable_list_without_boss_leaves_after_settle_seconds(clock: _Clock) -> None:
    bot = _flow_bot(clock)  # the clock only moves with the bot's own sleeps
    watcher = FakeWatcher([_at(clock, *_crowd(LIST_18))])

    outcome = bot._play_zobo_room(watcher, START_TIME)

    assert outcome.reason == "no top boss"
    assert outcome.had_boss is False
    assert outcome.unreadable is False
    assert SETTLE_MIN <= clock.t - START_TIME <= SETTLE_MAX
    bot.hold.assert_not_called()
    bot.tap.assert_not_called()


def test_a_list_that_keeps_changing_leaves_at_the_wait_cap(clock: _Clock) -> None:
    bot = _flow_bot(clock)
    sizes = iter(range(1, 1000))
    watcher = FakeWatcher(
        [lambda: RoomState(ARENA, ROOM_ID, _crowd(next(sizes)), clock.t)]
    )

    outcome = bot._play_zobo_room(watcher, START_TIME)

    cap = bot.get_settings().zobo_hunt.boss_wait_max_seconds
    assert outcome.reason == "no top boss"
    assert cap <= clock.t - START_TIME <= cap + 1


# --- Buffs at once, fresh by room id, quiet loop ---------------------------------

BUFF_DELAY = 0.4
SECOND_ROOM = "30:627:8:5:9999"
POLL_PASSES = 10
WAIT_SECONDS_BEFORE_BOSS = 3.0


@pytest.fixture
def bot(clock: _Clock) -> _Bot:
    """A bot showing the arena X and both buff labels, with its clock attached."""
    game = _flow_bot(
        clock,
        {
            zobo_hunt.ZOBO_HUNT_ARENA_CLOSE,
            zobo_hunt.ZOBO_HUNT_RAGE_BUTTON,
            zobo_hunt.ZOBO_HUNT_TARGET_LOCK_BUTTON,
        },
    )
    inner = game.find_any_template.side_effect

    def find(templates: list[str], **kwargs: object) -> SimpleNamespace | None:
        clock.events.append(f"find:{templates[0]}")
        return inner(templates, **kwargs)

    game.find_any_template.side_effect = find
    game.clock = clock
    return game


def test_first_fight_pass_taps_both_buffs_before_any_screenshot(
    bot: _Bot,
) -> None:
    clock = bot.clock
    watcher = FakeWatcher([_at(clock, BOSS_TID), _at(clock, OTHER_TID)])

    bot._play_zobo_room(watcher, clock.t)

    assert _tapped(bot) == BLIND_BUFFS  # rage first, then target lock
    assert clock.events[:2] == ["tap", "tap"]  # nothing looked at the screen first


def test_later_fight_passes_press_only_visible_buffs(bot: _Bot) -> None:
    clock = bot.clock
    bot.shown.discard(zobo_hunt.ZOBO_HUNT_TARGET_LOCK_BUTTON)  # lock is counting down
    watcher = FakeWatcher(
        [_at(clock, BOSS_TID), _at(clock, BOSS_TID), _at(clock, OTHER_TID)]
    )

    bot._play_zobo_room(watcher, clock.t)

    assert _tapped(bot) == [*BLIND_BUFFS, zobo_hunt.ZOBO_HUNT_RAGE_BUTTON]
    assert f"find:{zobo_hunt.ZOBO_HUNT_TARGET_LOCK_BUTTON}" in clock.events


def test_buff_delay_is_logged_and_in_the_outcome(
    bot: _Bot,
    run_hunt: Callable[[_Hunt], _Hunt],
    caplog: pytest.LogCaptureFixture,
) -> None:
    clock = bot.clock
    clock.t = START_TIME + BUFF_DELAY  # the first tap comes 0.4 s after the scan
    boss = RoomState(ARENA, ROOM_ID, (BOSS_TID,), START_TIME, None, START_TIME)
    watcher = FakeWatcher([boss, _at(clock, OTHER_TID)])

    outcome = bot._play_zobo_room(watcher, START_TIME)

    assert outcome.buff_delay == pytest.approx(BUFF_DELAY)
    assert outcome.room_id == ROOM_ID

    hunt = _Hunt([_outcome(buff_delay=BUFF_DELAY)], choose=[True, False])
    run_hunt(hunt)
    room_lines = [
        m for m in _messages(caplog, "INFO") if m.startswith("Zobo Hunt room")
    ]
    assert room_lines[0].endswith("boss gone, buffs 0.4s after the boss was read.")


def test_fight_pass_does_not_wait_for_the_arena_screenshot_check(bot: _Bot) -> None:
    clock = bot.clock
    watcher = FakeWatcher([_at(clock, BOSS_TID), _at(clock, OTHER_TID)])

    bot._play_zobo_room(watcher, clock.t)

    # No screenshot of any kind (the arena X included) before the first tap.
    assert clock.events.index("tap") == 0


def test_arena_check_runs_at_most_once_per_interval(bot: _Bot) -> None:
    clock = bot.clock
    looks: list[float] = []
    inner = bot.find_any_template.side_effect

    def find(templates: list[str], **kwargs: object) -> SimpleNamespace | None:
        if templates[0] == zobo_hunt.ZOBO_HUNT_ARENA_CLOSE:
            looks.append(clock.t)
        return inner(templates, **kwargs)

    bot.find_any_template.side_effect = find
    # A room that never becomes ready: 0.2 s polls for the whole ready timeout.
    watcher = FakeWatcher([lambda: RoomState(ARENA, ROOM_ID, (), clock.t)])

    bot._play_zobo_room(watcher, clock.t)

    assert len(looks) >= POLL_PASSES // 2
    gaps = [b - a for a, b in itertools.pairwise(looks)]
    assert all(gap >= zobo_hunt._ARENA_CHECK_SECONDS - 1e-6 for gap in gaps)
    waited = clock.t - START_TIME
    assert len(looks) <= waited / zobo_hunt._ARENA_CHECK_SECONDS + 1


def test_play_room_acts_on_a_state_with_a_new_room_id_read_before_entry(
    bot: _Bot,
) -> None:
    clock = bot.clock
    entered = clock.t
    early = RoomState(ARENA, SECOND_ROOM, (BOSS_TID,), entered - 0.5, None, entered)
    gone = RoomState(ARENA, SECOND_ROOM, (OTHER_TID,), clock.t)
    watcher = FakeWatcher([early, gone])

    outcome = bot._play_zobo_room(watcher, entered, previous_room_id=ROOM_ID)

    assert outcome.had_boss is True
    assert outcome.room_id == SECOND_ROOM
    assert _tapped(bot)[:2] == BLIND_BUFFS


def test_room_loop_passes_the_previous_room_id(
    run_hunt: Callable[[_Hunt], _Hunt],
) -> None:
    hunt = _Hunt(
        [_outcome(room_id=ROOM_ID), _outcome(room_id=SECOND_ROOM), _outcome()],
        choose=[True] * THREE_ROOMS + [False],
    )

    run_hunt(hunt)

    passed = [
        c.kwargs["previous_room_id"] for c in hunt.bot._play_zobo_room.call_args_list
    ]
    assert passed == [None, ROOM_ID, SECOND_ROOM]


def test_common_buttons_are_checked_at_most_once_per_interval_while_waiting(
    bot: _Bot,
) -> None:
    clock = bot.clock
    calls: list[float] = []

    def common() -> bool:
        calls.append(clock.t)
        clock.events.append("common")
        return False

    bot._tap_common_button.side_effect = common
    boss_at = START_TIME + WAIT_SECONDS_BEFORE_BOSS
    boss_at = START_TIME + WAIT_SECONDS_BEFORE_BOSS
    seen_boss = []

    def latest() -> RoomState:
        if clock.t >= boss_at and not seen_boss:
            seen_boss.append(True)
            return _at(clock, BOSS_TID)()
        if seen_boss:
            return _at(clock, OTHER_TID)()
        return RoomState(ARENA, ROOM_ID, (), clock.t)

    watcher = FakeWatcher([latest])

    bot._play_zobo_room(watcher, START_TIME)

    assert len(calls) >= 2  # still looked at, only throttled
    gaps = [b - a for a, b in itertools.pairwise(calls)]
    assert all(gap >= zobo_hunt._COMMON_BUTTON_CHECK_SECONDS - 1e-6 for gap in gaps)
    assert len(calls) <= WAIT_SECONDS_BEFORE_BOSS / 1.0 + 1
    # The pass that read the boss took no common-button screenshot before the tap:
    # the event before the first tap is the previous pass's sleep or arena look.
    assert _tapped(bot)[:2] == BLIND_BUFFS
    assert clock.events[clock.events.index("tap") - 1] != "common"
    assert calls[-1] < boss_at


# --- Leftover lock buff ------------------------------------------------------------
LOCK_WAIT_STATES = 3


def _lock_state(clock: _Clock, shooting: bool | None, *units: int) -> RoomState:
    """A state read right now with ``lock_shooting`` set."""
    return RoomState(ARENA, ROOM_ID, units, clock.t, None, clock.t, shooting, None)


def test_first_fight_skips_the_lock_tap_when_the_lock_is_running(
    bot: _Bot,
) -> None:
    clock = bot.clock
    watcher = FakeWatcher(
        [
            lambda: _lock_state(clock, True, BOSS_TID),
            _at(clock, OTHER_TID),
        ]
    )

    bot._play_zobo_room(watcher, clock.t)

    assert _tapped(bot) == [RAGE_XY]  # rage tapped, lock not tapped


def test_entering_waits_for_the_lock_buff_to_end(
    bot: _Bot, caplog: pytest.LogCaptureFixture
) -> None:
    clock = bot.clock
    watcher = FakeWatcher(
        [
            lambda: _lock_state(clock, True),
            lambda: _lock_state(clock, True),
            lambda: _lock_state(clock, False),
        ]
    )

    with caplog.at_level("INFO"):
        entered = bot._enter_zobo_room(watcher, first=False)

    assert clock.sleeps == [zobo_hunt._LOCK_DRAIN_POLL_SECONDS] * 2
    assert clock.events[-1] == "tap"  # the start button after the wait
    assert entered == START_TIME + 2 * zobo_hunt._LOCK_DRAIN_POLL_SECONDS
    waiting = [r for r in caplog.records if "lock buff to end" in r.getMessage()]
    assert len(waiting) == 1


def test_entering_wait_is_capped(bot: _Bot) -> None:
    clock = bot.clock
    watcher = FakeWatcher([lambda: _lock_state(clock, True)])

    entered = bot._enter_zobo_room(watcher, first=False)

    waited = entered - START_TIME
    cap = zobo_hunt._LOCK_DRAIN_MAX_SECONDS
    assert cap <= waited <= cap + zobo_hunt._LOCK_DRAIN_POLL_SECONDS + 1e-6
    assert clock.events[-1] == "tap"


def test_entering_does_not_wait_when_the_setting_is_off_or_the_state_is_unknown_or_stale(  # noqa: E501
    bot: _Bot,
) -> None:
    clock = bot.clock
    settings = Settings()
    settings.zobo_hunt.wait_for_lock_end = False
    bot.get_settings = MagicMock(return_value=settings)
    bot._enter_zobo_room(FakeWatcher([lambda: _lock_state(clock, True)]), first=False)
    assert clock.sleeps == []

    bot.get_settings = MagicMock(return_value=Settings())
    bot._enter_zobo_room(FakeWatcher([lambda: _lock_state(clock, None)]), first=False)
    bot._enter_zobo_room(FakeWatcher([None]), first=False)
    assert clock.sleeps == []

    old = _lock_state(clock, True)
    clock.t += Settings().zobo_hunt.max_state_age_seconds + 1  # read long ago
    bot._enter_zobo_room(FakeWatcher([old]), first=False)
    assert clock.sleeps == []
