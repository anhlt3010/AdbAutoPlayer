"""Tests of the Zobo hunt leave/fight decision."""

import pytest
from adb_auto_player.games.clash_of_critters.zobo_room.decision import (
    Action,
    Decision,
    Phase,
    decide,
)
from adb_auto_player.games.clash_of_critters.zobo_room.state import RoomState

ENTERED = 100.0
TIMEOUT = 8.0
MAX_AGE = 8.0

READY_BOSS = (2008, 1001)
READY_NO_BOSS = (1001, 1002)


def _state(read_at: float, units: tuple[int, ...] = READY_BOSS) -> RoomState:
    return RoomState(
        arena=8, room_id="30:627:8:5:2740", unit_tids=units, read_at=read_at
    )


def _run(phase, state, now, first_fresh_at, error) -> Decision:
    return decide(
        state,
        phase=phase,
        now=now,
        entered_at=ENTERED,
        first_fresh_at=first_fresh_at,
        ready_timeout=TIMEOUT,
        max_age=MAX_AGE,
        error=error,
    )


E = Phase.ENTERING
F = Phase.FIGHTING


@pytest.mark.parametrize(
    ("phase", "state", "now", "first_fresh_at", "error", "expected"),
    [
        (E, None, 101, None, False, Action.WAIT),
        (E, None, 101, None, True, Action.UNREADABLE),
        (E, _state(99), 101, None, False, Action.WAIT),
        (E, _state(101, ()), 103, 101, False, Action.WAIT),
        (E, _state(101, ()), 109.5, 101, False, Action.UNREADABLE),
        (E, _state(101, ()), 109.5, None, False, Action.WAIT),
        (E, _state(101, READY_BOSS), 102, 101, False, Action.FIGHT),
        (E, _state(101, READY_NO_BOSS), 102, 101, False, Action.LEAVE),
        (F, _state(110, READY_BOSS), 111, 101, False, Action.FIGHT),
        (F, _state(110, READY_NO_BOSS), 111, 101, False, Action.LEAVE),
        (F, _state(110, READY_BOSS), 119, 101, False, Action.UNREADABLE),
        (F, _state(110, (2008,)), 111, 101, False, Action.FIGHT),
        (F, _state(110, ()), 111, 101, False, Action.UNREADABLE),
        (F, _state(99), 111, 101, True, Action.UNREADABLE),
    ],
)
def test_decide(phase, state, now, first_fresh_at, error, expected):
    assert _run(phase, state, now, first_fresh_at, error).action is expected


def test_decision_has_reason():
    decision = _run(F, _state(110, READY_NO_BOSS), 111, 101, False)
    assert decision.reason
    with pytest.raises(AttributeError):
        decision.reason = "x"  # type: ignore[misc]


SETTLE = 2.0
BOSS_WAIT_MAX = 10.0


def _settled(phase, state, now, first_fresh_at, unit_stable_for) -> Decision:
    return decide(
        state,
        phase=phase,
        now=now,
        entered_at=ENTERED,
        first_fresh_at=first_fresh_at,
        ready_timeout=TIMEOUT,
        max_age=MAX_AGE,
        error=False,
        unit_stable_for=unit_stable_for,
        settle_seconds=SETTLE,
        boss_wait_max=BOSS_WAIT_MAX,
    )


def test_fighting_staleness_uses_completion_time():
    old_scan = RoomState(8, "30:627:8:5:2740", READY_BOSS, 100.0, None, 110.0)
    # read_at is 13 s old but the scan finished 3 s ago: still fresh
    assert _run(F, old_scan, 113.0, 101, False).action is Action.FIGHT
    # finished 9 s ago: too old
    late = _run(F, old_scan, 119.0, 101, False)
    assert late.action is Action.UNREADABLE
    assert late.reason == "state too old"


def test_boss_in_a_partial_list_fights_at_once():
    decision = _settled(E, _state(101, READY_BOSS), 101.2, 101.0, 0.0)
    assert decision.action is Action.FIGHT
    assert decision.reason == "top boss in room"


def test_no_boss_waits_while_the_unit_list_is_changing():
    decision = _settled(E, _state(103, READY_NO_BOSS), 103.0, 100.0, 0.5)
    assert decision.action is Action.WAIT
    assert decision.reason == "unit list still changing"


def test_no_boss_leaves_when_the_list_is_stable():
    decision = _settled(E, _state(103, READY_NO_BOSS), 103.0, 100.0, SETTLE)
    assert decision.action is Action.LEAVE
    assert decision.reason == "no top boss"


def test_no_boss_leaves_at_the_wait_cap():
    state = _state(110, READY_NO_BOSS)
    decision = _settled(E, state, 110.0, 100.0, 0.0)
    assert (decision.action, decision.reason) == (Action.LEAVE, "no top boss")
    assert _settled(E, state, 109.9, 100.0, 0.0).action is Action.WAIT


def test_fighting_boss_gone_is_immediate_even_with_a_changing_list():
    decision = _settled(F, _state(110, READY_NO_BOSS), 110.5, 100.0, 0.0)
    assert (decision.action, decision.reason) == (Action.LEAVE, "boss gone")


OLD_ROOM = "30:627:8:5:2000"
NEW_ROOM = "30:627:8:5:2740"


def _with_previous(state: RoomState, previous: str | None) -> Decision:
    return decide(
        state,
        phase=E,
        now=101.0,
        entered_at=ENTERED,
        first_fresh_at=None,
        ready_timeout=TIMEOUT,
        max_age=MAX_AGE,
        error=False,
        previous_room_id=previous,
    )


def test_state_with_a_new_room_id_is_fresh_even_if_its_scan_started_before_entry():
    state = _state(99)  # scan started 1 s before the room was entered
    assert state.room_id == NEW_ROOM
    assert _with_previous(state, OLD_ROOM).action is Action.FIGHT


def test_state_with_the_previous_room_id_is_not_fresh():
    decision = _with_previous(_state(99), NEW_ROOM)
    assert decision.action is Action.WAIT
    assert decision.reason == "waiting for the first read"


def test_first_room_of_a_run_accepts_any_ready_state_with_a_room_id_after_entry():
    assert _with_previous(_state(100.5), None).action is Action.FIGHT
    # a room id left in memory from before the entry is not trusted without a
    # previous room to compare with
    assert _with_previous(_state(99), None).action is Action.WAIT


def _locked(shooting, target, units=READY_BOSS) -> RoomState:
    return RoomState(8, "30:627:8:5:2740", units, 110.0, None, 110.0, shooting, target)


def test_lock_moved_off_the_top_boss_leaves():
    decision = _run(F, _locked(True, 2001, (2008, 2001)), 111, 101, False)
    assert (decision.action, decision.reason) == (
        Action.LEAVE,
        "lock left the top boss",
    )


def test_lock_on_the_top_boss_keeps_fighting():
    decision = _run(F, _locked(True, 2008, (2008, 2001)), 111, 101, False)
    assert decision.action is Action.FIGHT


@pytest.mark.parametrize("target", [None, 0])
def test_no_lock_target_keeps_fighting(target):
    decision = _run(F, _locked(True, target), 111, 101, False)
    assert decision.action is Action.FIGHT


@pytest.mark.parametrize("shooting", [False, None])
def test_lock_idle_never_leaves_by_the_lock_rule(shooting):
    decision = _run(F, _locked(shooting, 2001, (2008, 2001)), 111, 101, False)
    assert decision.action is Action.FIGHT
