"""Room state of the Zobo hunt (standard library only, no device access)."""

import re
from dataclasses import dataclass

MAX_ARENA = 10
MAX_BOSS_ARENA = 8
BOSS_BASE = 2000
BULLET_COST = 1
# Multiplier of the bullet cost per arena 1..10 (a shot in arena 8 costs 200).
ARENA_MAGNI = (1, 2, 5, 10, 20, 50, 100, 200, 500, 1000)

_ROOM_ID_PATTERN = re.compile(r"^\d+:\d+:(\d+)(?::|$)")


def arena_from_room_id(room_id: str | None) -> int | None:
    """Return the arena of a room id such as ``30:627:8:5:2740`` (8)."""
    if not room_id:
        return None
    match = _ROOM_ID_PATTERN.match(room_id)
    return int(match.group(1)) if match else None


def top_boss_for(arena: int) -> int:
    """Return the tid of the top boss of an arena (clamped at arena 8)."""
    return BOSS_BASE + min(arena, MAX_BOSS_ARENA)


def shot_cost(arena: int) -> int | None:
    """Return the bullets one shot costs in an arena, None outside 1..10."""
    if not 1 <= arena <= len(ARENA_MAGNI):
        return None
    return BULLET_COST * ARENA_MAGNI[arena - 1]


def shots_fired(start: int | None, now: int | None, arena: int | None) -> int | None:
    """Return the shots fired since the balance was ``start``.

    Args:
        start: Bullet balance before the first shot.
        now: Bullet balance now.
        arena: Arena of the room (decides the cost of a shot).

    Returns:
        Whole shots paid for (0 when the balance went up), None when a balance or
        the arena is unknown or the arena has no cost.
    """
    if start is None or now is None or arena is None:
        return None
    cost = shot_cost(arena)
    if cost is None:
        return None
    return max(0, start - now) // cost


@dataclass(frozen=True)
class RoomState:
    """What the game memory says about the current room."""

    arena: int | None
    room_id: str | None
    unit_tids: tuple[int, ...]
    read_at: float
    bullets: int | None = None
    # End of the scan (``read_at`` is its start); None when unknown.
    completed_at: float | None = None
    # Controller ``_isLockShooting`` (the Khóa Mục Tiêu buff fires); None = unknown.
    lock_shooting: bool | None = None
    # ``_unitTid`` of the unit the own player's lock aims at; None when there is no
    # target, the unit is not in ``_units`` or the own player is unknown.
    lock_target_tid: int | None = None

    def finished_at(self) -> float:
        """Return when the scan ended, ``read_at`` when that is unknown."""
        return self.read_at if self.completed_at is None else self.completed_at

    def is_ready(self) -> bool:
        """Whether the room is fully loaded and its arena is trustworthy."""
        if not self.room_id or not self.unit_tids or self.arena is None:
            return False
        if arena_from_room_id(self.room_id) != self.arena:
            return False
        return 1 <= self.arena <= MAX_ARENA

    def top_boss(self) -> int | None:
        """Return the top boss tid of this room, or None when not ready."""
        if not self.is_ready() or self.arena is None:
            return None
        return top_boss_for(self.arena)

    def has_top_boss(self) -> bool:
        """Whether the room is ready and holds its top boss."""
        boss = self.top_boss()
        return boss is not None and boss in self.unit_tids
