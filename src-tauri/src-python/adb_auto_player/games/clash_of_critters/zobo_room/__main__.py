"""Check that this machine can read the Zobo hunt room (``python -m zobo_room``).

  python -m zobo_room status --adb <path to adb.exe> --serial <host:port>

Read only: nothing is tapped and nothing is written to the game's memory.
Options: --adb (default ``adb``), --serial (default 127.0.0.1:7555).
Run it from the folder that contains the ``zobo_room`` folder, with the game open
and, for a full check, inside a Zobo hunt room.
"""

from __future__ import annotations

import argparse

try:
    from adb_auto_player.games.clash_of_critters.quick_formation.rootshell import (
        make_shell,
    )
except ImportError:  # run as ``python -m zobo_room`` from games/clash_of_critters/
    from quick_formation.rootshell import make_shell

from .reader import TrapRoomReader
from .state import RoomState

_FIRST_BOSS_TID = 2001


def format_status(
    environment: str | None, state: RoomState | None, error: str | None
) -> str:
    """Return the report of the ``status`` command, one fact per line.

    Args:
        environment: Text of ``TrapRoomReader.environment()``, None when unknown.
        state: The room read, None when the read failed.
        error: Why the read failed, None when it worked.

    Returns:
        The lines, ending with ``Bullets:`` and ``Lock:`` lines (after ``Verdict:``).
    """
    lines = [f"Game: {environment or 'unknown'}"]
    lines.append(f"Reader: ERROR {error}" if error else "Reader: OK")
    arena = state.arena if state else None
    room_id = state.room_id if state else None
    lines.append(f"Arena: {arena if arena is not None else 'none'}")
    lines.append(f"Room: {room_id or 'none'}")
    top_boss = state.top_boss() if state else None
    if state is not None and top_boss is not None:
        where = "IN ROOM" if state.has_top_boss() else "not in room"
        lines.append(f"Top boss {top_boss}: {where}")
    else:
        lines.append("Top boss: none")
    bosses = sorted(
        t for t in (state.unit_tids if state else ()) if t >= _FIRST_BOSS_TID
    )
    lines.append(f"Bosses in room: {bosses}")
    if error or state is None:
        verdict = "cannot read"
    elif state.is_ready():
        verdict = "works"
    else:
        verdict = "not in a room, enter one and run again"
    lines.append(f"Verdict: {verdict}")
    bullets = state.bullets if state else None
    lines.append(f"Bullets: {bullets if bullets is not None else 'unreadable'}")
    shooting = state.lock_shooting if state else None
    lock = "unknown" if shooting is None else "shooting" if shooting else "idle"
    target = state.lock_target_tid if state else None
    lines.append(f"Lock: {lock}, target tid {target if target is not None else 'none'}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    """Run the command line.

    Args:
        argv: Arguments, ``sys.argv[1:]`` when None.

    Returns:
        0 when the room can be read (or no room is open), 1 when it cannot.
    """
    parser = argparse.ArgumentParser(prog="zobo_room")
    parser.add_argument("command", choices=("status",))
    parser.add_argument("--adb", default="adb")
    parser.add_argument("--serial", default="127.0.0.1:7555")
    args = parser.parse_args(argv)

    shell = make_shell(args.adb, args.serial)
    reader = TrapRoomReader(shell)
    state: RoomState | None = None
    error: str | None = None
    try:
        state = reader.read()
    except Exception as exc:
        error = f"{type(exc).__name__}: {exc}"
    try:
        environment: str | None = reader.environment()
    except Exception:
        environment = None
    close = getattr(shell, "close", None)
    if close is not None:
        close()
    report = format_status(environment, state, error)
    print(report)
    return 1 if error or state is None else 0


if __name__ == "__main__":
    raise SystemExit(main())
