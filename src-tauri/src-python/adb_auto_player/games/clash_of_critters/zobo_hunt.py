"""Zobo Hunt of Clash of Critters: templates, constants and the arena choice."""

import logging
from dataclasses import dataclass
from time import monotonic, sleep
from typing import TYPE_CHECKING

from adb_auto_player.game import Game
from adb_auto_player.models.geometry import Point
from adbutils import _utils

from .quick_formation.rootshell import Shell, make_shell
from .zobo_room.decision import Action, Phase, decide, is_fresh
from .zobo_room.reader import TrapRoomReader
from .zobo_room.state import RoomState, shots_fired
from .zobo_room.watcher import RoomWatcher

# Trophy card of the Zobo Hunt event on the pinball screen. Cropped to the Zobo face on
# the trophy only: the coin bubble, the number and the "ends in N days" label change.
ZOBO_HUNT_ICON = "zobo_hunt_icon.png"
# Text of the "Bắt Đầu Ngay" button on the Zobo Hunt screen.
ZOBO_HUNT_START_BUTTON = "zobo_hunt_start_button.png"
# "X" close button at the bottom of the arena; shown for the whole hunt.
ZOBO_HUNT_ARENA_CLOSE = "zobo_hunt_arena_close.png"
# Buff labels. While a buff runs its label is replaced by a countdown, so a visible
# label means the buff is ready to be pressed again.
ZOBO_HUNT_RAGE_BUTTON = "zobo_hunt_rage_button.png"  # "Cuồng Nộ"
ZOBO_HUNT_TARGET_LOCK_BUTTON = "zobo_hunt_target_lock_button.png"  # "Khóa Mục Tiêu"
_ZOBO_HUNT_BUFF_LOG = {
    ZOBO_HUNT_RAGE_BUTTON: "Activating Cuồng Nộ.",
    ZOBO_HUNT_TARGET_LOCK_BUTTON: "Activating Khóa Mục Tiêu.",
}
# Arrows that flip through the arenas of the start screen, and the title of the
# Vienzobo arena.
ZOBO_HUNT_ARENA_NEXT = "zobo_hunt_arena_next.png"
ZOBO_HUNT_ARENA_PREV = "zobo_hunt_arena_prev.png"
ZOBO_HUNT_TITLE_VIENZOBO = "zobo_hunt_title_vienzobo.png"
# Centres of the buff labels on a real room capture (``zobo-5.png``, the template
# matches of the two labels); the labels sit on their buttons, so a tap on them
# presses the buff. Pressed blind on the first fight pass of a room: both buffs
# are ready when the room starts.
_RAGE_POINT = Point(975, 1481)
_TARGET_LOCK_POINT = Point(974, 1691)
# Holding the arena keeps shooting; buffs are re-checked after every hold.
_ZOBO_HUNT_HOLD_POINT = Point(540, 950)

# Arrow taps per direction before the arena choice gives up, and the pause after a tap
# for the page to change.
_MAX_ARENA_PAGES = 12
_PAGE_SETTLE_SECONDS = 0.5

# First room of a run: pause on the start screen so the player can be loaded.
_START_SCREEN_WAIT_SECONDS = 20
# Wait for the watcher's first report: one step per second, at most 60 s.
_START_WAIT_STEP_SECONDS = 1
_START_WAIT_MAX_STEPS = 60
# The start button must show before it is tapped, the arena X after.
_START_BUTTON_TIMEOUT_SECONDS = 10
_ROOM_OPEN_TIMEOUT_SECONDS = 15
# Pause between two looks at the room while waiting for a readable state.
_ZOBO_POLL_SECONDS = 0.2
# The arena X is looked for at most this often (a screenshot per look).
_ARENA_CHECK_SECONDS = 1.0
# Common buttons (popups) are looked for at most this often while waiting: each look
# is a screenshot, and the watcher is polled every ``_ZOBO_POLL_SECONDS``.
_COMMON_BUTTON_CHECK_SECONDS = 1.0
# The arena X not seen for this long means the room closed under us.
_ARENA_GONE_SECONDS = 10
# Leaving: tap the X, wait, look for the start screen.
_LEAVE_ATTEMPTS = 5
_LEAVE_SLEEP_SECONDS = 2  # per attempt, polled every ``_LEAVE_POLL_SECONDS``
_LEAVE_POLL_SECONDS = 0.3
# A lock buff still firing is waited for before a new room is entered: poll step
# and the longest wait (the buff lasts ~18.8 s).
_LOCK_DRAIN_POLL_SECONDS = 0.3
_LOCK_DRAIN_MAX_SECONDS = 20
# Failed reads in a row that make a room unreadable (one is usually a room change).
_MAX_TRANSIENT_ERRORS = 3

# Pinball screen: how long the event icon may take to show, and the unreadable rooms
# in a row that stop a run.
_EVENT_ICON_TIMEOUT_SECONDS = 10
_MAX_UNREADABLE_ROOMS = 3

# Wording of the root how-to copied from the RootUnavailable log of ``deploy.py``
# (quick deploy needs the same shell root).
_ROOT_HOWTO = (
    "Cách bật: bật root của giả lập, mở KernelSU > Superuser > Shell "
    "(com.android.shell) và bật công tắc Superuser, rồi kiểm tra "
    'adb shell "su -c id" ra uid=0(root). Hướng dẫn có ảnh: mục '
    "'Xếp đội hình nhanh' trên trang chủ CocAutoPlayer."
)

_ROOM_CLOSED_REASON = "room closed"
_NO_FRESH_READ_REASON = "no fresh read"
_SHOT_LIMIT_REASON = "shot limit"
_NO_BALANCE_WARNING = "bullet balance unreadable: shot limit off"


def format_zobo_summary(rooms: int, rooms_with_boss: int, unreadable_rooms: int) -> str:
    """Summarise a run.

    Args:
        rooms: Rooms played.
        rooms_with_boss: Rooms where the top boss showed up.
        unreadable_rooms: Rooms whose state could not be read.

    Returns:
        One line for the log.
    """
    return (
        f"Zobo Hunt: {rooms} phòng, {rooms_with_boss} phòng có boss, "
        f"{unreadable_rooms} phòng không đọc được."
    )


@dataclass(frozen=True)
class RoomOutcome:
    """How one room ended."""

    arena: int | None
    had_boss: bool
    unreadable: bool
    reason: str
    seconds: float
    shots: int | None = None
    room_id: str | None = None
    buff_delay: float | None = None


def _room_line(outcome: RoomOutcome) -> str:
    """Return the log line of a finished room."""
    shots_text = f", shots {outcome.shots}" if outcome.shots is not None else ""
    buff_text = (
        f", buffs {outcome.buff_delay:.1f}s after the boss was read"
        if outcome.buff_delay is not None
        else ""
    )
    return (
        f"Zobo Hunt room: arena {outcome.arena}, {outcome.seconds:.1f}s, boss "
        f"{'yes' if outcome.had_boss else 'no'}, "
        f"{outcome.reason}{shots_text}{buff_text}."
    )


def _log_unreadable_stop(error: Exception | None) -> None:
    """Log why the run stops after too many unreadable rooms."""
    logging.error(
        f"Zobo Hunt: {_MAX_UNREADABLE_ROOMS} rooms in a row could not be read "
        f"({error if error else 'no reader error'}), stopping. {_ROOT_HOWTO}"
    )


def _first_balance(baseline: int | None, state: RoomState) -> int | None:
    """Keep the baseline, or take the balance of a state when there is none yet."""
    return state.bullets if baseline is None else baseline


def _adb_executable() -> str:
    """Return the path of the adb executable the app uses."""
    return _utils.adb_path()


def _track_units(
    state: RoomState | None,
    entered_at: float,
    units_key: tuple[int, ...] | None,
    changed_at: float,
    previous_room_id: str | None = None,
) -> tuple[tuple[int, ...] | None, float, float]:
    """Follow how long the unit list of the fresh states has been unchanged.

    Args:
        state: Latest state of the watcher, if any.
        entered_at: Monotonic time the room was entered.
        units_key: Sorted unit tids of the previous fresh state.
        changed_at: ``finished_at()`` of the first state with that key.
        previous_room_id: Room id of the room played before, None for the first.

    Returns:
        The new key, the new change time and the seconds the list was stable
        (0.0 without a fresh state).
    """
    if state is None or not is_fresh(state, entered_at, previous_room_id):
        return units_key, changed_at, 0.0
    key = tuple(sorted(state.unit_tids))
    if key != units_key:
        units_key, changed_at = key, state.finished_at()
    return units_key, changed_at, state.finished_at() - changed_at


class ZoboHuntMixin(Game):
    """The Zobo Hunt flow: event, arena choice, rooms and the loop over them."""

    # One warning per run when the bullet balance cannot be read.
    _zobo_balance_warned = False

    if TYPE_CHECKING:

        def _tap_common_button(self) -> bool:
            """Tap a button that may appear on any screen (``ClashOfCritters``)."""
            ...

        def _open_pinball_screen(self) -> None:
            """Make sure the pinball screen is shown (``ClashOfCritters``)."""
            ...

    def _zobo_hunt(self) -> None:
        """Play Zobo Hunt rooms one after the other until a stop rule applies.

        Stops when no arena can be started, when the X does not lead back to the
        start screen, or after three unreadable rooms in a row. The task can also
        be stopped by the player.
        """
        self.open_eyes(device_streaming=False)
        shell = self._zobo_shell()
        reader = TrapRoomReader(shell)
        watcher = RoomWatcher(reader)
        rooms = rooms_with_boss = unreadable_rooms = 0
        self._zobo_balance_warned = False
        try:
            watcher.start()
            logging.info(reader.environment())
            entered_at: float | None = None
            first = True
            previous_room_id: str | None = None
            if self.find_any_template([ZOBO_HUNT_ARENA_CLOSE]) is not None:
                logging.info("Already in the Zobo Hunt arena.")
                entered_at = monotonic()
                first = False
            else:
                self._open_zobo_hunt_event()

            unreadable_streak = 0
            while True:
                if entered_at is None:
                    if not self._choose_zobo_arena():
                        logging.error("Zobo Hunt: no arena can be started, stopping.")
                        break
                    entered_at = self._enter_zobo_room(watcher, first=first)
                first = False
                outcome = self._play_zobo_room(
                    watcher, entered_at, previous_room_id=previous_room_id
                )
                previous_room_id = outcome.room_id or previous_room_id
                entered_at = None
                rooms += 1
                rooms_with_boss += outcome.had_boss
                unreadable_rooms += outcome.unreadable
                logging.info(_room_line(outcome))
                unreadable_streak = unreadable_streak + 1 if outcome.unreadable else 0
                too_many_unreadable = unreadable_streak >= _MAX_UNREADABLE_ROOMS
                if too_many_unreadable:
                    # Logged before leaving, so a failed leave cannot hide it.
                    _log_unreadable_stop(watcher.last_error)
                if not self._leave_zobo_room():
                    logging.error(
                        "Zobo Hunt: the X did not lead back to the start screen, "
                        "stopping."
                    )
                    break
                if too_many_unreadable:
                    break
        finally:
            watcher.stop()
            close = getattr(shell, "close", None)
            if close is not None:
                close()
            logging.info(format_zobo_summary(rooms, rooms_with_boss, unreadable_rooms))

    def _zobo_shell(self) -> Shell:
        """Return the root shell of the RAM reader.

        A persistent root shell on the device of this profile; the per-call shell
        of the device when that cannot be set up.
        """

        def per_call(command: str) -> bytes:
            return self.device.d.shell(command, encoding=None)

        try:
            client = getattr(self.device.d, "_client", None)
            return make_shell(
                _adb_executable(),
                self.device.d.serial,
                fallback=per_call,
                host=getattr(client, "host", None),
                port=getattr(client, "port", None),
            )
        except Exception as error:
            logging.warning(f"Zobo Hunt: persistent root shell not used ({error}).")
            return per_call

    def _open_zobo_hunt_event(self) -> None:
        """Open the Zobo Hunt event so that its start screen shows.

        Raises:
            GameTimeoutError: The icon or the event screen was not found in time.
        """
        if self.find_any_template([ZOBO_HUNT_START_BUTTON]) is None:
            self._open_pinball_screen()
            icon = self.wait_for_template(
                ZOBO_HUNT_ICON,
                timeout=_EVENT_ICON_TIMEOUT_SECONDS,
                timeout_message="Zobo Hunt icon not found on Pinball screen.",
            )
            logging.info("Opening Zobo Hunt.")
            self.tap(icon, log=False)
        else:
            logging.info("Already on Zobo Hunt screen.")
        self.wait_for_template(
            ZOBO_HUNT_START_BUTTON,
            timeout=_EVENT_ICON_TIMEOUT_SECONDS,
            timeout_message="Zobo Hunt screen did not open.",
        )

    def _choose_zobo_arena(self) -> bool:
        """Flip to the Vienzobo arena, or to the last arena that can be started.

        Returns:
            True when the page left on screen shows the start button.
        """
        for _ in range(_MAX_ARENA_PAGES):
            on_title = self.find_any_template([ZOBO_HUNT_TITLE_VIENZOBO]) is not None
            has_start = self.find_any_template([ZOBO_HUNT_START_BUTTON]) is not None
            if on_title and has_start:
                return True
            if on_title:
                logging.info("Vienzobo arena is locked, using the last open one.")
                break
            if not self._tap_arena_arrow(ZOBO_HUNT_ARENA_NEXT):
                break
        else:
            logging.info("Vienzobo arena not found, using the last open one.")

        for _ in range(_MAX_ARENA_PAGES):
            if not self._tap_arena_arrow(ZOBO_HUNT_ARENA_NEXT):
                break

        for _ in range(_MAX_ARENA_PAGES):
            if self.find_any_template([ZOBO_HUNT_START_BUTTON]) is not None:
                return True
            if not self._tap_arena_arrow(ZOBO_HUNT_ARENA_PREV):
                break
        if self.find_any_template([ZOBO_HUNT_START_BUTTON]) is not None:
            return True

        logging.error("Zobo Hunt: no arena with a start button found.")
        return False

    def _tap_arena_arrow(self, arrow: str) -> bool:
        """Tap an arena arrow if it shows and let the page change.

        Args:
            arrow: Template of the next or previous arrow.

        Returns:
            True if the arrow was tapped.
        """
        match = self.find_any_template([arrow])
        if match is None:
            return False
        self.tap(match, log=False)
        sleep(_PAGE_SETTLE_SECONDS)
        return True

    def _enter_zobo_room(self, watcher: RoomWatcher, *, first: bool) -> float:
        """Press "Bắt Đầu Ngay" and wait for the room to open.

        Args:
            watcher: Reader of the room; the start is held back until it reported.
            first: True for the first room of a run (waits for the player).

        Returns:
            Monotonic time of the tap on the start button.

        Raises:
            GameTimeoutError: The start button or the room did not show in time.
        """
        start = self.wait_for_template(
            ZOBO_HUNT_START_BUTTON,
            timeout=_START_BUTTON_TIMEOUT_SECONDS,
            timeout_message="Zobo Hunt screen did not open.",
        )
        if first:
            logging.info(
                f"Chờ {_START_SCREEN_WAIT_SECONDS}s để người dùng thay đổi setting"
                " phù hợp"
            )
            sleep(_START_SCREEN_WAIT_SECONDS)
        for _ in range(_START_WAIT_MAX_STEPS):
            if watcher.has_reported:
                break
            sleep(_START_WAIT_STEP_SECONDS)
        self._wait_for_lock_end(watcher)
        entered_at = monotonic()
        logging.info("Starting Zobo Hunt room.")
        self.tap(start, log=False)
        self.wait_for_template(
            ZOBO_HUNT_ARENA_CLOSE,
            timeout=_ROOM_OPEN_TIMEOUT_SECONDS,
            timeout_message="Zobo Hunt room did not open.",
        )
        return entered_at

    def _wait_for_lock_end(self, watcher: RoomWatcher) -> None:
        """Wait until a Khóa Mục Tiêu buff left over from the last room ended.

        The buff keeps firing in the next room, where a shot may cost far more.
        Waits (polling) only while the latest state, read less than
        ``max_state_age_seconds`` ago, says the lock is shooting, for at most
        ``_LOCK_DRAIN_MAX_SECONDS``; an unknown or old state never waits.

        Args:
            watcher: Reader of the room.
        """
        zobo = self.get_settings().zobo_hunt
        if not zobo.wait_for_lock_end:
            return
        deadline = monotonic() + _LOCK_DRAIN_MAX_SECONDS
        logged = False
        while True:
            state = watcher.latest()
            now = monotonic()
            if (
                state is None
                or state.lock_shooting is not True
                or now - state.finished_at() > zobo.max_state_age_seconds
                or now >= deadline
            ):
                return
            if not logged:
                logging.info("Waiting for the lock buff to end.")
                logged = True
            sleep(_LOCK_DRAIN_POLL_SECONDS)

    def _play_zobo_room(
        self,
        watcher: RoomWatcher,
        entered_at: float,
        previous_room_id: str | None = None,
    ) -> RoomOutcome:
        """Fight in the room while its top boss is there.

        Nothing is shot or pressed before the first FIGHT decision. Every pass
        reads the watcher and decides first; the arena X is looked for (a
        screenshot) at most every ``_ARENA_CHECK_SECONDS``, after the pass, so it
        never delays a FIGHT pass. The first FIGHT pass taps both buff points at
        once, the later ones press the buffs whose label shows. The room ends
        with reason "shot limit" once ``max_shots_per_room`` shots were paid for
        (bullet balance against the one read before the first fight) while the top
        boss is still there.

        Args:
            watcher: Reader of the room.
            entered_at: Monotonic time the room was entered.
            previous_room_id: Room id of the room played before (None for the
                first room of a run); a state with another id is fresh even when
                its scan started before ``entered_at``.

        Returns:
            How the room ended.
        """
        zobo = self.get_settings().zobo_hunt
        phase = Phase.ENTERING
        first_fresh_at: float | None = None
        had_boss = False
        arena: int | None = None
        room_id: str | None = None
        arena_seen_at = arena_checked_at = common_checked_at = monotonic()
        baseline: int | None = None
        shots: int | None = None
        units_key: tuple[int, ...] | None = None
        units_changed_at = 0.0
        buff_delay: float | None = None
        buffed = False

        def outcome(unreadable: bool, reason: str, now: float) -> RoomOutcome:
            return RoomOutcome(
                arena,
                had_boss,
                unreadable,
                reason,
                now - entered_at,
                shots,
                room_id,
                buff_delay,
            )

        while True:
            now = monotonic()
            state = watcher.latest()
            if state is not None:
                arena = state.arena
                if is_fresh(state, entered_at, previous_room_id):
                    room_id = state.room_id
                    if first_fresh_at is None:
                        first_fresh_at = state.read_at
                    if phase is Phase.ENTERING:
                        baseline = _first_balance(baseline, state)
            units_key, units_changed_at, unit_stable_for = _track_units(
                state, entered_at, units_key, units_changed_at, previous_room_id
            )
            decision = decide(
                state,
                phase=phase,
                now=now,
                entered_at=entered_at,
                first_fresh_at=first_fresh_at,
                ready_timeout=zobo.room_ready_timeout_seconds,
                max_age=zobo.max_state_age_seconds,
                error=watcher.error_count >= _MAX_TRANSIENT_ERRORS,
                unit_stable_for=unit_stable_for,
                settle_seconds=zobo.unit_settle_seconds,
                boss_wait_max=zobo.boss_wait_max_seconds,
                previous_room_id=previous_room_id,
            )

            if decision.action is Action.WAIT:
                if (
                    phase is Phase.ENTERING
                    and first_fresh_at is None
                    and now - entered_at > zobo.room_ready_timeout_seconds
                ):
                    # decide() waits forever without a fresh state or an error.
                    logging.info("Zobo Hunt: no fresh read of the room.")
                    return outcome(True, _NO_FRESH_READ_REASON, now)
                common_checked_at = self._poll_common_buttons(now, common_checked_at)
                sleep(_ZOBO_POLL_SECONDS)
            elif decision.action is Action.FIGHT:
                had_boss = True
                phase = Phase.FIGHTING
                shots = self._count_shots(baseline, state, shots)
                if shots is not None and shots >= zobo.max_shots_per_room:
                    return outcome(False, _SHOT_LIMIT_REASON, monotonic())
                first_tap = self._fire(
                    zobo.hold_seconds,
                    first=not buffed,
                    lock_running=bool(state is not None and state.lock_shooting),
                )
                if first_tap is not None and state is not None:
                    buff_delay = first_tap - state.finished_at()
                buffed = True
            else:
                return outcome(
                    decision.action is Action.UNREADABLE,
                    decision.reason,
                    monotonic(),
                )

            now = monotonic()
            arena_checked_at, arena_seen_at, closed = self._look_for_arena(
                now, arena_checked_at, arena_seen_at
            )
            if closed:
                logging.info("Zobo Hunt room closed, stopping.")
                return outcome(False, _ROOM_CLOSED_REASON, now)

    def _poll_common_buttons(self, now: float, checked_at: float) -> float:
        """Tap a common button when the last look is old enough.

        Args:
            now: Current monotonic time.
            checked_at: Time of the last look.

        Returns:
            The time of the last look.
        """
        if now - checked_at < _COMMON_BUTTON_CHECK_SECONDS:
            return checked_at
        self._tap_common_button()
        return now

    def _look_for_arena(
        self, now: float, checked_at: float, seen_at: float
    ) -> tuple[float, float, bool]:
        """Look for the arena X when the last look is ``_ARENA_CHECK_SECONDS`` old.

        Args:
            now: Current monotonic time.
            checked_at: Time of the last look.
            seen_at: Time the X was last seen.

        Returns:
            The new ``checked_at``, the new ``seen_at`` and whether the X has
            been gone for ``_ARENA_GONE_SECONDS`` (the room closed).
        """
        if now - checked_at < _ARENA_CHECK_SECONDS:
            return checked_at, seen_at, False
        if self.find_any_template([ZOBO_HUNT_ARENA_CLOSE]) is not None:
            return now, now, False
        return now, seen_at, now - seen_at >= _ARENA_GONE_SECONDS

    def _count_shots(
        self, baseline: int | None, state: RoomState | None, last: int | None
    ) -> int | None:
        """Return the shots fired in the room (``last`` when there is no state).

        Logs one warning per run when there is no baseline balance to count from.
        """
        if baseline is None and not self._zobo_balance_warned:
            self._zobo_balance_warned = True
            logging.warning(_NO_BALANCE_WARNING)
        if state is None:
            return last
        return shots_fired(baseline, state.bullets, state.arena)

    def _fire(
        self, hold_seconds: float, *, first: bool = False, lock_running: bool = False
    ) -> float | None:
        """Press the buffs, then hold the fire point.

        Args:
            hold_seconds: How long the fire point is held.
            first: True on the first fight pass of a room: both buff points are
                tapped at once (rage, then target lock), with no screenshot
                before. Otherwise only the buffs whose label shows are pressed.
            lock_running: True when the lock buff already fires (left over from
                the last room): the blind first pass skips its point.

        Returns:
            Monotonic time of the first buff tap when ``first``, else None.
        """
        first_tap: float | None = None
        if first:
            first_tap = monotonic()
            if lock_running:
                logging.info("Activating Cuồng Nộ (Khóa Mục Tiêu already running).")
            else:
                logging.info("Activating Cuồng Nộ and Khóa Mục Tiêu.")
            self.tap(_RAGE_POINT, log=False)
            if not lock_running:
                self.tap(_TARGET_LOCK_POINT, log=False)
        else:
            for buff, message in _ZOBO_HUNT_BUFF_LOG.items():
                result = self.find_any_template([buff])
                if result is not None:
                    logging.info(message)
                    self.tap(result, log=False)
        self.hold(_ZOBO_HUNT_HOLD_POINT, duration=hold_seconds, log=False)
        return first_tap

    def _leave_zobo_room(self) -> bool:
        """Tap the arena X until the start screen shows again.

        Returns:
            True once the start button shows, False after the last attempt.
        """
        for _ in range(_LEAVE_ATTEMPTS):
            close = self.find_any_template([ZOBO_HUNT_ARENA_CLOSE])
            if close is not None:
                self.tap(close, log=False)
            waited = 0.0
            while waited < _LEAVE_SLEEP_SECONDS:
                sleep(_LEAVE_POLL_SECONDS)
                waited += _LEAVE_POLL_SECONDS
                if self.find_any_template([ZOBO_HUNT_START_BUTTON]) is not None:
                    return True
        return False
