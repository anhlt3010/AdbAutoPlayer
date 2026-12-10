"""Leave/fight decision of the Zobo hunt (standard library only)."""

from dataclasses import dataclass
from enum import Enum, auto

from .state import RoomState


_LOCK_LEFT_REASON = "lock left the top boss"


class Phase(Enum):
    """Where the bot is in the room."""

    ENTERING = auto()
    FIGHTING = auto()


class Action(Enum):
    """What the bot should do next."""

    WAIT = auto()
    FIGHT = auto()
    LEAVE = auto()
    UNREADABLE = auto()


@dataclass(frozen=True)
class Decision:
    """An action and a short English reason for the log."""

    action: Action
    reason: str


def is_fresh(
    state: RoomState | None, entered_at: float, previous_room_id: str | None = None
) -> bool:
    """Whether a state describes the room entered at ``entered_at``.

    A scan that started after the entry is fresh. So is a scan that started
    before it but already holds a room id other than the one of the room played
    before (``previous_room_id``): it was read in the new room, and waiting for a
    newer scan would only delay the first shot. Without a previous room (the
    first room of a run) only the scan time counts, a room id left in memory by
    an earlier game cannot be told from the new one.

    Args:
        state: State of the watcher, if any.
        entered_at: Monotonic time the room was entered.
        previous_room_id: Room id of the room played before, None for the first.

    Returns:
        True when the state belongs to the new room.
    """
    if state is None:
        return False
    if state.read_at >= entered_at:
        return True
    return (
        previous_room_id is not None
        and bool(state.room_id)
        and state.room_id != previous_room_id
    )


def _fresh(
    state: RoomState | None, entered_at: float, previous_room_id: str | None
) -> RoomState | None:
    """Drop a state that does not belong to the room entered."""
    return state if is_fresh(state, entered_at, previous_room_id) else None


def _boss_decision(state: RoomState, leave_reason: str) -> Decision:
    if state.has_top_boss():
        return Decision(Action.FIGHT, "top boss in room")
    return Decision(Action.LEAVE, leave_reason)


def _decide_fighting(state: RoomState, now: float, max_age: float) -> Decision:
    if now - state.finished_at() > max_age:
        return Decision(Action.UNREADABLE, "state too old")
    if not state.is_ready():
        return Decision(Action.UNREADABLE, "room not readable")
    if (
        state.has_top_boss()
        and state.lock_shooting is True
        and state.lock_target_tid  # None or 0: a gap between targets
        and state.lock_target_tid != state.top_boss()
    ):
        return Decision(Action.LEAVE, _LOCK_LEFT_REASON)
    return _boss_decision(state, "boss gone")


def _decide_entering(
    state: RoomState,
    now: float,
    first_fresh_at: float | None,
    ready_timeout: float,
    unit_stable_for: float,
    settle_seconds: float,
    boss_wait_max: float,
) -> Decision:
    if state.is_ready():
        if state.has_top_boss():
            return Decision(Action.FIGHT, "top boss in room")
        waited = 0.0 if first_fresh_at is None else now - first_fresh_at
        if unit_stable_for >= settle_seconds or waited >= boss_wait_max:
            return Decision(Action.LEAVE, "no top boss")
        return Decision(Action.WAIT, "unit list still changing")
    if first_fresh_at is None or now - first_fresh_at <= ready_timeout:
        return Decision(Action.WAIT, "room not ready yet")
    return Decision(Action.UNREADABLE, "room never became ready")


def decide(
    state: RoomState | None,
    *,
    phase: Phase,
    now: float,
    entered_at: float,
    first_fresh_at: float | None,
    ready_timeout: float,
    max_age: float,
    error: bool,
    unit_stable_for: float = float("inf"),
    settle_seconds: float = 0.0,
    boss_wait_max: float = 0.0,
    previous_room_id: str | None = None,
) -> Decision:
    """Decide whether to wait, fight, leave, or give up on the room.

    Args:
        state: Latest room state from the watcher, if any.
        phase: Entering the room or already fighting in it.
        now: Current monotonic time.
        entered_at: Monotonic time the room was entered.
        first_fresh_at: When the first state after entry arrived, if any.
        ready_timeout: Seconds a fresh state may stay not ready while entering.
        max_age: Seconds after which a state is too old while fighting.
        error: Whether the watcher reports a read error (the caller decides how
            many failed reads in a row count).
        unit_stable_for: Seconds the unit list has been unchanged (the defaults
            keep the immediate "no top boss" leave).
        settle_seconds: Stable seconds needed before "no top boss" is declared.
        boss_wait_max: Cap, from the first fresh state, on waiting for the list.
        previous_room_id: Room id of the room played before (None for the first
            room of a run); a state with another room id is fresh even when its
            scan started before ``entered_at``.

    Returns:
        The decision with a short reason.
    """
    usable = _fresh(state, entered_at, previous_room_id)
    if usable is None:
        if error:
            return Decision(Action.UNREADABLE, "memory unreadable")
        return Decision(Action.WAIT, "waiting for the first read")

    if phase is Phase.FIGHTING:
        return _decide_fighting(usable, now, max_age)
    return _decide_entering(
        usable,
        now,
        first_fresh_at,
        ready_timeout,
        unit_stable_for,
        settle_seconds,
        boss_wait_max,
    )
