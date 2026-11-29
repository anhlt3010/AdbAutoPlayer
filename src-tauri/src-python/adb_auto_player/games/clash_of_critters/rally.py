"""Tự Động Tổng Tấn Công of Clash of Critters: join the rallies of the alliance.

The bot waits on the pinball screen for the megaphone on the "Săn Vàng" button,
opens the hunt map, joins one open "Tổng Tấn Công" card and leaves the map again.
"""

from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

import cv2
import numpy as np

# Templates (cut from real 1080x1920 screens; only the static parts).
# Hình chiếc loa in the bubble above the "Săn Vàng" button of the pinball screen
# (x 395-480, y 1685-1765).
RALLY_MEGAPHONE = "rally_megaphone.png"
# White X in the bottom bar of the hunt map (x 500-580, y 1810-1880).
RALLY_MAP_CLOSE = "rally_map_close.png"
# Labels under a "Tổng Tấn Công" card, text only (the avatar behind them changes).
RALLY_STATUS_FULL = "rally_status_full.png"  # red "Đã đầy"
RALLY_STATUS_JOINED = "rally_status_joined.png"  # green "Đã tham gia"
RALLY_STATUS_WAITING = "rally_status_waiting.png"  # white "Đang chờ"
# Buttons of the join screen, text only.
RALLY_JOIN_BUTTON = "rally_join_button.png"  # green "Tham gia"
RALLY_PENDING_BUTTON = "rally_pending_button.png"  # grey "Chờ chấp thuận"

# The cyan "Tổng Tấn Công!" title of a card. Cards draw it at different sizes, so a
# template does not fit them all: it is found by colour (OpenCV hue 85-100, bright).
_TITLE_HUE = (85, 100)
_TITLE_MIN_SATURATION = 170
_TITLE_MIN_VALUE = 230
# The map lies between the top bar and the bottom bar; the HUD sits outside of it.
_MAP_TOP, _MAP_BOTTOM = 110, 1780
# The letters are joined into one blob with a dilation of this size.
_TITLE_JOIN_SIZE = 25
_TITLE_MIN_AREA = 800
_TITLE_WIDTH = (140, 200)  # of the joined blob
_TITLE_HEIGHT = (80, 120)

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


def find_card_titles(screenshot: np.ndarray) -> list[tuple[int, int, int, int]]:
    """Find the "Tổng Tấn Công" titles on the hunt map.

    Args:
        screenshot: BGR screenshot at 1080x1920.

    Returns:
        (x, y, width, height) of each title, in no particular order.
    """
    hsv = cv2.cvtColor(screenshot, cv2.COLOR_BGR2HSV)
    hue, saturation, value = hsv[..., 0], hsv[..., 1], hsv[..., 2]
    mask = (
        (hue >= _TITLE_HUE[0])
        & (hue <= _TITLE_HUE[1])
        & (saturation >= _TITLE_MIN_SATURATION)
        & (value >= _TITLE_MIN_VALUE)
    ).astype(np.uint8)
    mask[:_MAP_TOP] = 0
    mask[_MAP_BOTTOM:] = 0
    joined = cv2.dilate(
        mask,
        cv2.getStructuringElement(cv2.MORPH_RECT, (_TITLE_JOIN_SIZE, _TITLE_JOIN_SIZE)),
    )
    _, _, stats, _ = cv2.connectedComponentsWithStats(joined)
    margin = _TITLE_JOIN_SIZE // 2
    return [
        (int(x) + margin, int(y) + margin, int(w) - 2 * margin, int(h) - 2 * margin)
        for x, y, w, h, area in stats[1:]
        if area >= _TITLE_MIN_AREA
        and _TITLE_WIDTH[0] <= w <= _TITLE_WIDTH[1]
        and _TITLE_HEIGHT[0] <= h <= _TITLE_HEIGHT[1]
    ]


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
