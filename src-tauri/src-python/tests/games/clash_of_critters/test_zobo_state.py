"""Offline tests of the Zobo room state (no device needed)."""

from adb_auto_player.games.clash_of_critters.zobo_room.state import (
    RoomState,
    arena_from_room_id,
    shot_cost,
    shots_fired,
    top_boss_for,
)


def test_top_boss_for_clamps_at_8():
    assert [top_boss_for(a) for a in (1, 4, 8, 9, 10)] == [2001, 2004, 2008, 2008, 2008]


def test_arena_from_room_id():
    assert arena_from_room_id("30:627:8:5:2740") == 8
    assert arena_from_room_id("30:627:1:5:351") == 1
    assert arena_from_room_id(None) is None
    assert arena_from_room_id("garbage") is None


def state(arena=8, room="30:627:8:5:2740", tids=(1104, 2008), at=0.0):
    return RoomState(arena, room, tuple(tids), at)


def test_ready_needs_room_units_and_matching_arena():
    assert state().is_ready()
    assert not state(room=None).is_ready()
    assert not state(tids=()).is_ready()
    assert not state(arena=4).is_ready()  # stale _dungeonID
    assert not state(arena=0, room="30:627:0:5:1").is_ready()
    assert not state(arena=11, room="30:627:11:5:1").is_ready()
    assert not state(arena=None).is_ready()


def test_has_top_boss_only_when_ready():
    assert state().has_top_boss()
    assert not state(tids=(1104, 2007)).has_top_boss()
    assert not state(arena=4, tids=(2008,)).has_top_boss()  # not ready
    assert state(arena=9, room="30:627:9:5:1", tids=(2008,)).has_top_boss()


def test_shot_cost_follows_the_arena_multiplier():
    assert [shot_cost(a) for a in range(1, 11)] == [
        1,
        2,
        5,
        10,
        20,
        50,
        100,
        200,
        500,
        1000,
    ]
    assert shot_cost(0) is None
    assert shot_cost(11) is None


def test_shots_fired_divides_the_balance_drop_by_the_cost():
    assert shots_fired(114241, 114185, 1) == 56
    assert shots_fired(1_000_000, 998_800, 8) == 6
    assert shots_fired(1_000_000, 1_000_050, 8) == 0  # balance went up
    assert shots_fired(None, 5, 1) is None
    assert shots_fired(5, None, 1) is None
    assert shots_fired(5, 4, None) is None
    assert shots_fired(5, 4, 0) is None


def test_room_state_bullets_default_is_none():
    assert state().bullets is None
    assert RoomState(8, "30:627:8:5:2740", (2008,), 0.0, 77).bullets == 77


def test_state_completed_at_defaults_to_read_at():
    s = RoomState(8, "30:627:8:5:2740", (2008,), 5.0)
    assert s.completed_at is None
    assert s.finished_at() == 5.0


def test_state_finished_at_uses_completed_at():
    s = RoomState(8, "30:627:8:5:2740", (2008,), 5.0, None, 9.5)
    assert s.finished_at() == 9.5
    assert s.read_at == 5.0


def test_room_state_lock_fields_default_to_none():
    room = state()
    assert room.lock_shooting is None
    assert room.lock_target_tid is None
    full = RoomState(8, "30:627:8:5:2740", (2008,), 0.0, None, None, True, 2002)
    assert (full.lock_shooting, full.lock_target_tid) == (True, 2002)
