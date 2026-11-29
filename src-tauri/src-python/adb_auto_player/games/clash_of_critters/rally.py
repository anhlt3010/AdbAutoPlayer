"""Tự Động Tổng Tấn Công of Clash of Critters: join the rallies of the alliance.

The bot waits on the pinball screen for the megaphone on the "Săn Vàng" button,
opens the hunt map, joins one open "Tổng Tấn Công" card and leaves the map again.
"""

from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

# View directions of a spiral, in turn: right, down, left, up.
_SPIRAL_DIRECTIONS = ((1, 0), (0, 1), (-1, 0), (0, -1))


class CardStatus(StrEnum):
    """What the label under a "Tổng Tấn Công" card says."""

    OPEN = "open"  # no label: nobody is waiting yet
    WAITING = "waiting"  # "Đang chờ"
    FULL = "full"  # "Đã đầy"
    JOINED = "joined"  # "Đã tham gia"


@dataclass(frozen=True)
class RallyCard:
    """A "Tổng Tấn Công" card on the hunt map.

    Attributes:
        x: Centre x of the card's title.
        y: Centre y of the card's title.
        status: What its label says.
    """

    x: int
    y: int
    status: CardStatus


def pick_candidate(cards: Sequence[RallyCard]) -> RallyCard | None:
    """Choose the card to join.

    Args:
        cards: The cards on the screen.

    Returns:
        The topmost card that is neither full nor already joined (the leftmost
        one on a tie), or None when there is none.
    """
    open_cards = [
        card
        for card in cards
        if card.status not in (CardStatus.FULL, CardStatus.JOINED)
    ]
    if not open_cards:
        return None
    return min(open_cards, key=lambda card: (card.y, card.x))


def spiral_moves(count: int) -> list[tuple[int, int]]:
    """Steps of the map view along a spiral around its start.

    The segments are 1, 1, 2, 2, 3, 3, ... steps long and go right, down, left,
    up, right, ... so no position is visited twice.

    Args:
        count: How many steps.

    Returns:
        Unit steps (dx, dy): dx > 0 moves the view right, dy > 0 down.
    """
    moves: list[tuple[int, int]] = []
    length = 1
    turn = 0
    while len(moves) < count:
        for _ in range(length):
            if len(moves) == count:
                break
            moves.append(_SPIRAL_DIRECTIONS[turn % len(_SPIRAL_DIRECTIONS)])
        turn += 1
        if turn % 2 == 0:
            length += 1
    return moves


class RejoinGate:
    """Keeps the bot from opening the hunt map again right after a visit.

    The rally just joined can still show as waiting, so the bot would join it
    again and again.
    """

    def __init__(self, cooldown_seconds: float) -> None:
        """Start without a past visit.

        Args:
            cooldown_seconds: Minimum time between two visits.
        """
        self._cooldown = cooldown_seconds
        self._last_entry: float | None = None

    def may_enter(self, megaphone_visible: bool, now: float) -> bool:
        """Tell whether the hunt map may be opened now.

        Args:
            megaphone_visible: The megaphone is shown on the "Săn Vàng" button.
            now: Current `monotonic()` time.

        Returns:
            True when the megaphone shows and the cooldown is over.
        """
        if not megaphone_visible:
            return False
        return self._last_entry is None or now - self._last_entry >= self._cooldown

    def entered(self, now: float) -> None:
        """Record a visit of the hunt map.

        Args:
            now: `monotonic()` time of the visit.
        """
        self._last_entry = now
