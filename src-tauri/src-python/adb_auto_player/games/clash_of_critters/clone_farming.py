"""Clone Farming: take a fresh account through the tutorial and up to 17k pinball.

Step 1 starts the game (``open_eyes``). Step 2 is the tutorial of a new account:
`_tutorial_step` handles its screens and the auto battle handles every other screen
(camp, stage map, the normal "Tiếp Tục" victory), so the run goes on into the
stages once the tutorial is over. Measured on 1080x1920 captures of a new account.
"""

import logging
import re

from adb_auto_player.games.clash_of_critters.auto_battle import (
    FIGHT_BUTTON,
    QUICK_DEPLOY_BUTTON,
    STAGE_MAP_MARKER,
    AutoBattleMixin,
)
from adb_auto_player.games.clash_of_critters.badge_dojo import master_dialog_shown
from adb_auto_player.models.geometry import Point
from adb_auto_player.ocr import RapidOCRBackend

# Speech box of the tutorial (white box across the bottom, like the Võ Đường master).
_DIALOG_TAP = Point(540, 1760)
# Tips of the tutorial preparation screens of stages 1-1 and 1-2 (text only).
TUTORIAL_DRAG_FIRST_TIP = "tutorial_drag_first_tip.png"  # "Kéo biểu tượng"
TUTORIAL_DRAG_SECOND_TIP = "tutorial_drag_second_tip.png"  # "Zapup muốn giúp..."
TUTORIAL_FRONT_LINE_TIP = "tutorial_front_line_tip.png"  # "Đặt Zapup ở tiền tuyến"
# "Quay lại" of the first victory screen (it has no "Tiếp Tục").
TUTORIAL_BACK_BUTTON = "tutorial_back_button.png"
_TUTORIAL_BACK_TAP = Point(540, 1790)
# "Đuổi đám Zobo đi để kiếm" of the "Giai Đoạn Vượt Ải 1-10" goal popup.
TUTORIAL_GOAL_POPUP = "tutorial_goal_popup.png"
_GOAL_POPUP_CLOSE = Point(540, 1850)
# "Zapup và các Tatari khác có thể tự" of the in-fight tip of stage 1-3; the hand
# points at the "A" (auto fight) button on the right.
TUTORIAL_AUTO_FIGHT_TIP = "tutorial_auto_fight_tip.png"
_AUTO_FIGHT_TAP = Point(1000, 1680)
# "Quay lại" under "Đang Tự Động Chiến Đấu...": back to the camp, the fight goes on
# in the small window. Shown in every auto fight, so it is pressed once only (the
# auto battle presses the camp's "Chiến Đấu" to go back to the fight).
TUTORIAL_AUTO_BACK_BUTTON = "tutorial_auto_back_button.png"
_AUTO_BACK_TAP = Point(540, 1825)
# Pinball balls in the bubble of a camp dig spot (a shovel digs it for the pinball
# shown under the balls). The camp scrolls, so the bubble is tapped where it is found.
CAMP_DIG_PINBALL = "camp_dig_pinball.png"
_PREP_FIGHT_TAP = Point(540, 1805)
# Tabs of the bottom bar (same files as ``main.PINBALL_TAB`` / ``main.CAMP_TAB``):
# "Pinball" shows on the camp screen, "Trại" on the pinball screen.
PINBALL_TAB = "pinball_tab.png"
CAMP_TAB = "camp_tab.png"
# Bi balance under the launch button of the pinball screen, "150/180" (left, top,
# right, bottom). The balance is the number before the slash; it can go over the
# number after it (181/180 was seen).
_BI_BALANCE_BOX = (370, 1625, 710, 1680)
_BI_BALANCE_PATTERN = re.compile(r"(\d+)\s*/\s*\d+")

# Tutorial screens answered with one tap: template -> (point, log message).
_TUTORIAL_TAPS = {
    TUTORIAL_BACK_BUTTON: (_TUTORIAL_BACK_TAP, "Tutorial victory, pressing Quay lại."),
    TUTORIAL_GOAL_POPUP: (_GOAL_POPUP_CLOSE, "Stage goal popup, closing it."),
    TUTORIAL_AUTO_FIGHT_TIP: (_AUTO_FIGHT_TAP, "Tutorial: auto fight on."),
    TUTORIAL_AUTO_BACK_BUTTON: (_AUTO_BACK_TAP, "Tutorial: back to the camp."),
}
_TUTORIAL_ONCE = {TUTORIAL_AUTO_BACK_BUTTON}
# Tutorial screens answered with one drag: template -> (from, to, log message).
# Stage 1-1: the tray holds Clucky above Zapup; stage 1-2: Zapup, at the second
# row, goes one row forward.
_TUTORIAL_DRAGS = {
    TUTORIAL_DRAG_FIRST_TIP: (
        Point(110, 1290),
        Point(540, 900),
        "Tutorial: deploying the first tatari.",
    ),
    TUTORIAL_DRAG_SECOND_TIP: (
        Point(110, 1490),
        Point(560, 700),
        "Tutorial: deploying the second tatari.",
    ),
    TUTORIAL_FRONT_LINE_TIP: (
        Point(540, 856),
        Point(540, 750),
        "Tutorial: moving Zapup to the front line.",
    ),
}


class CloneFarmingMixin(AutoBattleMixin):
    """Clone Farming steps on top of the auto battle."""

    # Templates of `_TUTORIAL_ONCE` already pressed in this run.
    _tutorial_used: set[str]
    # The pinball screen was seen in this run (its bi balance was logged).
    _balance_checked: bool

    def _clone_farming(self) -> None:
        self._tutorial_used = set()
        self._balance_checked = False
        # Step 1: open_eyes (in _run_auto_battle) starts the game when it is not
        # running and raises when it cannot be started.
        self._run_auto_battle(extra_step=self._clone_step)

    def _clone_step(self) -> bool:
        """Look at the screen before the auto battle does.

        Returns:
            True when the screen was handled here.
        """
        return self._tutorial_step() or self._dig_step() or self._balance_step()

    def _balance_step(self) -> bool:
        """Log the bi balance once per run (the pinball screen shows it).

        On the camp screen the pinball screen is opened once; there the balance is
        read and the auto battle goes on (it presses "Chiến Đấu" of that screen).
        Never touches the launch button.

        Returns:
            True when the pinball screen was opened here.
        """
        if self._balance_checked:
            return False
        if self.find_any_template([CAMP_TAB]) is not None:
            self._balance_checked = True
            balance = self.read_bi_balance()
            logging.info(f"Bi balance: {balance if balance is not None else '?'}")
            return False
        pinball = self.find_any_template([PINBALL_TAB])
        if pinball is None:
            return False
        logging.info("Opening the pinball screen to read the bi balance.")
        self.tap(pinball, log=False)
        return True

    def read_bi_balance(self) -> int | None:
        """Read the bi balance from the pinball screen.

        Returns:
            The balance, or None when it could not be read.
        """
        left, top, right, bottom = _BI_BALANCE_BOX
        crop = self.get_screenshot()[top:bottom, left:right]
        return parse_bi_balance(RapidOCRBackend().extract_text(crop))

    def _dig_step(self) -> bool:
        """Dig a camp spot that gives pinball (needs a shovel; won stages give them).

        Returns:
            True when a dig spot was tapped.
        """
        spot = self.find_any_template([CAMP_DIG_PINBALL])
        if spot is None:
            return False
        logging.info("Camp dig spot with pinball, digging it.")
        self.tap(spot, log=False)
        return True

    def _tutorial_step(self) -> bool:
        """Handle one tutorial screen.

        Returns:
            True when a tutorial screen was handled, False to let the auto battle
            look at the screen.
        """
        # Tips first: an in-fight tip is a white box across the bottom as well.
        tips = [*_TUTORIAL_TAPS, *_TUTORIAL_DRAGS]
        screen = self.find_any_template(
            [t for t in tips if t not in self._tutorial_used]
        )
        if screen is not None:
            if screen.template in _TUTORIAL_ONCE:
                self._tutorial_used.add(screen.template)
            if screen.template in _TUTORIAL_TAPS:
                point, message = _TUTORIAL_TAPS[screen.template]
                logging.info(message)
                self.tap(point, log=False)
            else:
                start, end, message = _TUTORIAL_DRAGS[screen.template]
                logging.info(message)
                self._drag_card(start, end)
            return True
        if master_dialog_shown(self.get_screenshot()):
            logging.info("Tutorial dialog, tapping it.")
            self.tap(_DIALOG_TAP, log=False)
            return True
        # A preparation screen without Quick Deploy (tutorial and first stages of a
        # new account, the field is kept between stages): just fight. With Quick
        # Deploy the auto battle plays it. "Chiến Đấu" also shows on the stage map.
        if (
            self.find_any_template([FIGHT_BUTTON]) is not None
            and self.find_any_template([QUICK_DEPLOY_BUTTON, STAGE_MAP_MARKER]) is None
        ):
            logging.info("Preparation screen without Quick Deploy, pressing Chiến Đấu.")
            self.tap(_PREP_FIGHT_TAP, log=False)
            return True
        return False


def parse_bi_balance(text: str) -> int | None:
    """Get the balance from the OCR text of the pinball counter ("150/180").

    Args:
        text: OCR text of the counter.

    Returns:
        The number before the slash, or None when there is none.
    """
    match = _BI_BALANCE_PATTERN.search(text)
    return int(match.group(1)) if match else None
