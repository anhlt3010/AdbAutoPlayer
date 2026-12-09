from adb_auto_player.games.clash_of_critters.zobo_room import RoomState
from adb_auto_player.games.clash_of_critters.zobo_room.__main__ import format_status

ENV = "game 0.53.1 (verified), abi x86_64"


def test_ready_room_works() -> None:
    state = RoomState(8, "30:627:8:5:2740", (1104, 2008, 2005), 1.0)
    assert format_status(ENV, state, None).splitlines() == [
        f"Game: {ENV}",
        "Reader: OK",
        "Arena: 8",
        "Room: 30:627:8:5:2740",
        "Top boss 2008: IN ROOM",
        "Bosses in room: [2005, 2008]",
        "Verdict: works",
        "Bullets: unreadable",
        "Lock: unknown, target tid none",
    ]


def test_ready_room_without_top_boss() -> None:
    state = RoomState(8, "30:627:8:5:2740", (1104, 2005), 1.0)
    lines = format_status(ENV, state, None).splitlines()
    assert lines[4] == "Top boss 2008: not in room"
    assert lines[5] == "Bosses in room: [2005]"
    assert lines[6] == "Verdict: works"
    assert lines[7] == "Bullets: unreadable"
    assert lines[8] == "Lock: unknown, target tid none"


def test_not_in_a_room() -> None:
    state = RoomState(None, None, (), 1.0)
    assert format_status(ENV, state, None).splitlines() == [
        f"Game: {ENV}",
        "Reader: OK",
        "Arena: none",
        "Room: none",
        "Top boss: none",
        "Bosses in room: []",
        "Verdict: not in a room, enter one and run again",
        "Bullets: unreadable",
        "Lock: unknown, target tid none",
    ]


def test_cannot_read() -> None:
    text = format_status(None, None, "RootUnavailable: no su")
    assert text.splitlines() == [
        "Game: unknown",
        "Reader: ERROR RootUnavailable: no su",
        "Arena: none",
        "Room: none",
        "Top boss: none",
        "Bosses in room: []",
        "Verdict: cannot read",
        "Bullets: unreadable",
        "Lock: unknown, target tid none",
    ]


def test_status_shows_the_bullet_line() -> None:
    state = RoomState(8, "30:627:8:5:2740", (1104, 2008), 1.0, 114241)
    lines = format_status(ENV, state, None).splitlines()
    assert lines[-2] == "Bullets: 114241"
    assert lines[-3] == "Verdict: works"
    unreadable = RoomState(8, "30:627:8:5:2740", (1104, 2008), 1.0)
    assert format_status(ENV, unreadable, None).splitlines()[-2] == (
        "Bullets: unreadable"
    )


def test_status_shows_the_lock_line() -> None:
    def last(shooting, target) -> str:
        state = RoomState(
            8, "30:627:8:5:2740", (1104, 2008), 1.0, 5, None, shooting, target
        )
        return format_status(ENV, state, None).splitlines()[-1]

    assert last(True, 2002) == "Lock: shooting, target tid 2002"
    assert last(False, None) == "Lock: idle, target tid none"
    assert last(None, None) == "Lock: unknown, target tid none"
