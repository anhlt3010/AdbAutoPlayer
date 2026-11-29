"""Tự Động Tổng Tấn Công of Clash of Critters: join the rallies of the alliance.

The bot waits on the pinball screen for the megaphone on the "Săn Vàng" button,
opens the hunt map, joins one open "Tổng Tấn Công" card and leaves the map again.
"""

import logging
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum
from time import monotonic, sleep

import cv2
import numpy as np
from adb_auto_player.exceptions import GameTimeoutError
from adb_auto_player.game import Game
from adb_auto_player.models.geometry import Point
from adb_auto_player.models.image_manipulation import CropRegions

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

# Where the label sits under a title: its box is searched from 5 to 55 px below the
# title and 30 px wider on each side. The avatar to tap is 35 px below the title.
_LABEL_TOP, _LABEL_BOTTOM, _LABEL_PAD = 5, 55, 30
_CARD_TAP_OFFSET = 35

# The home screens the bot waits on: "Camp" tab (pinball screen), "Pinball" tab (camp
# screen). The same file names as `main.PINBALL_TAB` / `main.CAMP_TAB`, which this
# module cannot import.
HOME_SCREENS = ["pinball_tab.png", "camp_tab.png"]

# Tap points (1080x1920). The "Săn Vàng" tab is the middle one of the bottom bar.
HUNT_TAB_POINT = Point(540, 1820)
RALLY_MAP_CLOSE_POINT = Point(540, 1845)  # X of the hunt map
RALLY_BACK_POINT = Point(85, 1800)  # arrow of the join screen

# Swiping the map: one step moves the view about two thirds of a screen sideways or
# a bit less than the map's height up/down, so the views overlap. The swipe stays in
# this box (left, top, right, bottom), clear of the HUD buttons around the map.
RALLY_SWIPE_DX, RALLY_SWIPE_DY = 700, 1100
RALLY_SWIPE_CENTRE = Point(540, 945)
RALLY_SWIPE_AREA = (160, 150, 920, 1540)
RALLY_SWIPE_SECONDS = 0.6
RALLY_SCROLL_SETTLE_SECONDS = 1.0  # the map glides after a swipe
_SETTLE_SECONDS = 1.0
_BACK_ATTEMPTS = 2  # presses of the arrow before the join screen is given up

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
        x: Where to tap the card (its avatar, below the title).
        y: Where to tap the card (its avatar, below the title).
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


_STATUS_OF_LABEL = {
    RALLY_STATUS_FULL: CardStatus.FULL,
    RALLY_STATUS_JOINED: CardStatus.JOINED,
    RALLY_STATUS_WAITING: CardStatus.WAITING,
}


class RallyMixin(Game):
    """The loop of the auto rally command."""

    def _tap_common_button(self) -> bool:
        """Tap a button that may appear on any screen (see ``ClashOfCritters``)."""
        raise NotImplementedError

    def _open_pinball_screen(self) -> None:
        """Make sure the pinball screen is shown (see ``ClashOfCritters``)."""
        raise NotImplementedError

    def _auto_rally(self) -> None:
        """Wait for rallies on the pinball screen and join one at a time.

        A hunt map left open by an earlier run is closed first. The loop stops
        when no known screen was seen for `rally.idle_limit_seconds`.
        """
        settings = self.settings.rally
        if self.find_any_template([RALLY_MAP_CLOSE]) is not None:
            logging.info("The hunt map is open, closing it.")
            self.tap(RALLY_MAP_CLOSE_POINT, log=False)
            sleep(_SETTLE_SECONDS)
        self._open_pinball_screen()

        gate = RejoinGate(settings.rejoin_cooldown_seconds)
        idle_since = monotonic()
        while monotonic() - idle_since < settings.idle_limit_seconds:
            if self._tap_common_button():
                idle_since = monotonic()
                sleep(settings.poll_seconds)
                continue
            screenshot = self.get_screenshot()
            megaphone = self.find_any_template([RALLY_MEGAPHONE], screenshot=screenshot)
            home = megaphone is not None or (
                self.find_any_template(HOME_SCREENS, screenshot=screenshot) is not None
            )
            if home:
                idle_since = monotonic()
            if gate.may_enter(megaphone is not None, monotonic()):
                logging.info("Megaphone seen, opening the hunt map.")
                gate.entered(monotonic())
                self._rally_visit()
                idle_since = monotonic()
                continue
            sleep(settings.poll_seconds)
        logging.warning("No known screen seen for a long time, stopping.")

    def _rally_visit(self) -> None:
        """Open the hunt map, join one open rally and leave the map again."""
        timeout = self.settings.rally.screen_timeout_seconds
        self.tap(HUNT_TAB_POINT, log=False)
        try:
            self.wait_for_template(
                RALLY_MAP_CLOSE,
                timeout=timeout,
                timeout_message="The hunt map did not open.",
            )
        except GameTimeoutError as error:
            logging.warning(str(error))
            return

        on_map = True
        card = self._find_rally_card()
        if card is None:
            logging.info("No open rally on the map.")
        else:
            logging.info("Opening a rally.")
            self.tap(Point(card.x, card.y), log=False)
            on_map = self._rally_join_screen()
        if on_map:
            self._close_rally_map()
        else:
            logging.warning("The hunt map did not come back, not tapping its X.")

    def _find_rally_card(self) -> RallyCard | None:
        """Look for a rally to join, swiping the map when the view has none.

        Returns:
            The card to join, or None when none was found in the views visited.
        """
        card = pick_candidate(self._read_rally_cards())
        if card is not None:
            return card
        for move in spiral_moves(self.settings.rally.max_scroll_steps):
            self._scroll_map(move)
            card = pick_candidate(self._read_rally_cards())
            if card is not None:
                return card
        return None

    def _scroll_map(self, move: tuple[int, int]) -> None:
        """Swipe the map so the view moves one step.

        Args:
            move: Unit step (dx, dy) of the view; the content is dragged the other
                way.
        """
        dx, dy = move
        half_x = dx * RALLY_SWIPE_DX // 2
        half_y = dy * RALLY_SWIPE_DY // 2
        centre = RALLY_SWIPE_CENTRE
        self.device.swipe(
            self._apply_vertical_offset(Point(centre.x + half_x, centre.y + half_y)),
            self._apply_vertical_offset(Point(centre.x - half_x, centre.y - half_y)),
            duration=RALLY_SWIPE_SECONDS,
        )
        sleep(RALLY_SCROLL_SETTLE_SECONDS)

    def _read_rally_cards(self) -> list[RallyCard]:
        """Read the "Tổng Tấn Công" cards on the screen.

        Returns:
            One card per title, with the status its label says (no label: OPEN).
        """
        screenshot = self.get_screenshot()
        height, width = screenshot.shape[:2]
        cards: list[RallyCard] = []
        for x, y, w, h in find_card_titles(screenshot):
            region = CropRegions(
                left=max(0, x - _LABEL_PAD),
                right=max(0, width - (x + w + _LABEL_PAD)),
                top=y + h + _LABEL_TOP,
                bottom=max(0, height - (y + h + _LABEL_BOTTOM)),
            )
            label = self.find_any_template(
                list(_STATUS_OF_LABEL),
                crop_regions=region,
                screenshot=screenshot,
            )
            status = (
                CardStatus.OPEN if label is None else _STATUS_OF_LABEL[label.template]
            )
            cards.append(RallyCard(x + w // 2, y + h + _CARD_TAP_OFFSET, status))
        return cards

    def _rally_join_screen(self) -> bool:
        """Join on the join screen (or give up) and go back to the map.

        Returns:
            True when the hunt map is shown again.
        """
        timeout = self.settings.rally.screen_timeout_seconds
        try:
            found = self.wait_for_any_template(
                [RALLY_JOIN_BUTTON, RALLY_PENDING_BUTTON],
                timeout=timeout,
                ensure_order=False,
                timeout_message="The join screen was not recognised.",
            )
        except GameTimeoutError as error:
            logging.warning(f"{error} Going back.")
            found = None
        if found is not None and found.template == RALLY_JOIN_BUTTON:
            logging.info("Joining the rally.")
            self.tap(found, log=False)
            try:
                self.wait_for_any_template(
                    [RALLY_PENDING_BUTTON],
                    timeout=timeout,
                    ensure_order=False,
                    timeout_message="The join screen did not change.",
                )
            except GameTimeoutError as error:
                logging.info(str(error))
        elif found is not None:
            logging.info("Waiting for the leader to accept, going back.")
        return self._back_to_rally_map()

    def _back_to_rally_map(self) -> bool:
        """Press the arrow of the join screen until the hunt map shows again.

        Returns:
            True when the map is shown, False when it did not come back.
        """
        timeout = self.settings.rally.screen_timeout_seconds
        for _ in range(_BACK_ATTEMPTS):
            self.tap(RALLY_BACK_POINT, log=False)
            try:
                self.wait_for_template(
                    RALLY_MAP_CLOSE,
                    timeout=timeout,
                    timeout_message="The hunt map did not come back.",
                )
            except GameTimeoutError:
                continue
            return True
        return False

    def _close_rally_map(self) -> None:
        """Tap the X of the hunt map and wait for the pinball or camp screen."""
        self.tap(RALLY_MAP_CLOSE_POINT, log=False)
        try:
            self.wait_for_any_template(
                HOME_SCREENS,
                timeout=self.settings.rally.screen_timeout_seconds,
                ensure_order=False,
                timeout_message="The pinball screen did not come back.",
            )
        except GameTimeoutError as error:
            logging.warning(str(error))
