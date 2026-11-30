"""Clone Farming: take a fresh account through the tutorial and up to 17k pinball.

Step 1 starts the game (``open_eyes``). Step 2 is the tutorial of a new account:
`_tutorial_step` handles its screens and the auto battle handles every other screen
(camp, stage map, the normal "Tiếp Tục" victory), so the run goes on into the
stages once the tutorial is over. Measured on 1080x1920 captures of a new account.

A stage lost ``blocked_stage_losses`` times in a row is blocked: the bot launches
pinball for candies (shared tatari exp, the level goes up by itself) until the
``target_tatari_level`` or the end of the bi budget, evolves the tatari that can
evolve, and fights again. Still blocked with no budget left: the run stops.
"""

import logging
import re
from time import sleep

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters.auto_battle import (
    DEFEAT_TITLE,
    FIGHT_BUTTON,
    PREP_REPORT_ICON,
    QUICK_DEPLOY_BUTTON,
    STAGE_MAP_MARKER,
    VICTORY_TITLE,
    AutoBattleMixin,
)
from adb_auto_player.games.clash_of_critters.badge_dojo import master_dialog_shown
from adb_auto_player.games.clash_of_critters.battle_layout import (
    BATTLE_LAYOUT,
    DRAG_MAX_RATIO,
    ELEMENT_ICON_BOX,
    PrepLayout,
    card_box,
    find_card_lefts,
)
from adb_auto_player.games.clash_of_critters.card_recognition import (
    classify_element,
    is_deployed,
)
from adb_auto_player.games.clash_of_critters.settings import CloneFarmingSettings
from adb_auto_player.models.geometry import Point
from adb_auto_player.models.image_manipulation import CropRegions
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
# "...thể triển khai thêm N Tatari. Tiếp tục chứ?" after Chiến Đấu while tray cards are
# left (stage 1-10): "Hủy" goes back to fill the free cells; once filled, "Xác Nhận"
# fights with what is on the field.
DEPLOY_MORE_POPUP = "clone_deploy_more_popup.png"
_DEPLOY_MORE_CANCEL = Point(285, 1117)
_DEPLOY_MORE_CONFIRM = Point(795, 1117)
# A free field cell is plain grass: the pixels of a square around its centre barely
# vary (std ~1); a unit or the trees of a locked cell vary a lot (> 12).
_FREE_CELL_HALF_SIZE = 40
_FREE_CELL_MAX_STD = 5.0
# An empty tray slot is the light tray background (cards are darker).
_EMPTY_SLOT_MIN_MEAN = 200
# A drop on a new account needs a slow drag (0.8 s did not register, 1.5 s did).
_FILL_DRAG_SECONDS = 1.5
_FILL_DRAG_ATTEMPTS = 2
_FILL_MAX_FAILED_CARDS = 2
# Round X of the popups stacked on the pinball screen after stage 1-20 (shop
# offers, "Tham Gia Cùng Chúng Tôi!", a reopened stage goal): right half of the X
# (the 18+ overlay covers the left half), searched in the top-right corner only
# (the bottom bar X looks the same).
POPUP_CLOSE_X = "clone_popup_close_x.png"
_CLOSE_X_REGION = CropRegions(left=0.8, bottom=0.8)
# Tabs of the bottom bar (same files as ``main.PINBALL_TAB`` / ``main.CAMP_TAB``):
# "Pinball" shows on the camp screen, "Trại" on the pinball screen.
PINBALL_TAB = "pinball_tab.png"
CAMP_TAB = "camp_tab.png"
# Bi balance under the launch button of the pinball screen, "150/180" (left, top,
# right, bottom). The balance is the number before the slash; it can go over the
# number after it (181/180 was seen).
_BI_BALANCE_BOX = (370, 1625, 710, 1680)
_BI_BALANCE_PATTERN = re.compile(r"(\d+)\s*/\s*\d+")
# Level badge and exp bar at the top of the pinball screen, OCR "6 1540/4000": the
# shared tatari level goes up by itself when the candies reach the number after /.
_LEVEL_BOX = (25, 45, 480, 110)
_LEVEL_PATTERN = re.compile(r"(\d+)\s+\d+\s*/\s*\d+")
# "Nâng Cấp" of the defeat screen: opens the pinball screen.
_DEFEAT_UPGRADE_TAP = Point(845, 1660)
# Launch button of the pinball screen; a hold launches balls (1 bi each), and a
# short hold already spent several bi, so the balance is read after every hold.
_LAUNCH_POINT = Point(540, 1530)
_LAUNCH_HOLD_SECONDS = 3.0
_SHORT_HOLD_SECONDS = 1.0
_SHORT_HOLD_BI = 15  # budget left under which the short hold is used
_SETTLE_SECONDS = 3.0
# Screens a launch can open: tapped where found. "Xác Nhận" of a new tatari (and of
# an evolution), "Tiến hóa!" of an evolution, "Quay lại" of a raid result.
CONFIRM_BUTTON = "clone_confirm_button.png"
EVOLVE_BUTTON = "clone_evolve_button.png"
RAID_BACK_BUTTON = "clone_raid_back.png"
# Tatari catch machine (opened by a "Xây Lại" milestone, "Rương Tatari" label): the
# drop button (540, 1650) drops one free catch ball. Out of balls it offers to trade
# 5 pinball for 5 balls: "Bỏ cuộc" refuses. "OK" closes "Đã Bắt Được!".
CATCH_MACHINE = "clone_catch_machine.png"
CATCH_GIVE_UP_BUTTON = "clone_catch_give_up.png"
OK_BUTTON = "ok_button.png"
_CATCH_DROP = Point(540, 1650)
_CATCH_DROP_SECONDS = 6.0
# "Báo Cáo Trận Đấu" of the preparation screen after a loss ("Báo Cáo" icon): the
# field again, one report column per lane (173 px apart, centred like the field
# columns 120 px apart), the lane the enemies broke through striped red.
_REPORT_SETTLE_SECONDS = 2.0
_REPORT_CLOSE = Point(540, 1845)
_REPORT_LANE_PITCH = 173
_REPORT_ROWS = (500, 1300)
_REPORT_RED_MIN_FRACTION = 0.3
_RED_HUE_MAX = 10
_RED_HUE_MIN = 170
_RED_MIN_SATURATION = 120
_RED_MIN_VALUE = 150
# A unit on a field cell makes its square vary much more (std 60-75) than the trees
# of a locked cell (12-35).
_UNIT_MIN_STD = 45.0
# A lane gives a unit only when it keeps one.
_MIN_DONOR_UNITS = 2
# Enemy panel of the preparation screen ("Cấp 16"): one column of Zobo per lane, at
# the lane's x; an element Zobo has a round element badge at its top right (rows of
# the panel 75 px apart, the first badge at y 171).
_BADGE_OFFSET_X = 36
_BADGE_ROWS_Y = (171, 246, 321)
_BADGE_HALF = 22
# The element wheel at the top left of the preparation screen: water -> fire ->
# grass -> rock -> lightning -> water, each beats the next one. Zobo element ->
# the element that beats it.
COUNTER_OF = {
    "fire": "water",
    "grass": "fire",
    "rock": "grass",
    "lightning": "rock",
    "water": "lightning",
}
# Raid target screen (another player's camp, "Chuyển Trại" button): tap one of the
# cyan rings around its tatari to raid it (the result has "Quay lại"). The rings
# spin, so they are found by colour: a cyan component about one ring wide.
RAID_TARGET = "clone_raid_switch_camp.png"
_RING_HSV_LOW = (88, 150, 180)
_RING_HSV_HIGH = (98, 255, 255)
_RING_RADIUS = 150
_RING_MIN_AREA = 2000
_MIN_COMPONENTS = 2  # the background is component 0
# Raid box game (another kind of raid, "Lượt thử còn lại: N"): 10 cardboard boxes,
# each tap opens one and costs a try (5 tries); a found tatari is attacked.
# shortcut: fixed box centres measured on one capture, tapped in turn; find them by
# colour if they ever move.
RAID_BOXES = "clone_raid_boxes_tries.png"
_RAID_BOX_CENTRES = [
    Point(135, 1360),
    Point(325, 1430),
    Point(545, 1450),
    Point(735, 1350),
    Point(915, 1420),
    Point(140, 1610),
    Point(330, 1690),
    Point(540, 1640),
    Point(755, 1680),
    Point(940, 1610),
]
_POPUP_BUTTONS = [
    CONFIRM_BUTTON,
    EVOLVE_BUTTON,
    RAID_BACK_BUTTON,
    CATCH_GIVE_UP_BUTTON,
    OK_BUTTON,
]
# Reward cards ("Thưởng Bất Ngờ!", a new tatari) close on a tap of the top area;
# event screens (the "Diệt Trừ Zobo" ranking opened after a level up) on the X of
# the bottom bar. Unknown screens get both, in turn.
_TOP_TAP = Point(540, 200)
_BOTTOM_CLOSE = Point(540, 1845)
_POPUP_TAPS = 40  # a catch machine round can take 30 drops
_POPUP_WAIT_SECONDS = 2.0
# Tatari collection: the filter button marks it; the green arrow + green "1/1" bar
# under a card means it can evolve (the card is above and right of the arrow).
TATARI_FILTER = "clone_tatari_filter.png"
EVOLVE_ARROW = "clone_evolve_arrow.png"
_EVOLVE_CARD_OFFSET = Point(84, -172)
_TATARI_TAB = Point(750, 1860)
_COLLECTION_CLOSE = Point(540, 1845)
_MAX_EVOLUTIONS = 6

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
    # Losses in a row (a win resets it), and whether the last poll was a defeat
    # screen (a defeat screen seen on two polls is one loss).
    _losses: int
    _on_defeat: bool
    # A blocked stage sent the bot to the pinball screen to upgrade.
    _upgrade_pending: bool
    # Bi spent on launches in this run; the last upgrade could spend nothing.
    _launch_spent: int
    _out_of_budget: bool
    # The free field cells were filled since the last result screen.
    _field_filled: bool
    # Boxes of the raid box game tapped in this run (the next one is tapped next).
    _boxes_tapped: int = 0
    # A loss happened: the next preparation screen reads its report and moves a
    # unit into the lane that broke.
    _reinforce_pending: bool

    def _clone_farming(self) -> None:
        self._tutorial_used = set()
        self._balance_checked = False
        self._losses = 0
        self._on_defeat = False
        self._upgrade_pending = False
        self._launch_spent = 0
        self._out_of_budget = False
        self._field_filled = False
        self._reinforce_pending = False
        # Step 1: open_eyes (in _run_auto_battle) starts the game when it is not
        # running and raises when it cannot be started.
        self._run_auto_battle(extra_step=self._clone_step)

    def _clone_step(self) -> bool:
        """Look at the screen before the auto battle does.

        Returns:
            True when the screen was handled here.
        """
        # Losses first: every poll must reach it, or a defeat screen seen before a
        # handled preparation screen is never cleared and the next loss is missed.
        return (
            self._loss_step()
            or self._deploy_more_step()
            or self._reinforce_step()
            or self._tutorial_step()
            or self._close_popup_step()
            or self._raid_step()
            or self._dig_step()
            or self._upgrade_step()
            or self._balance_step()
        )

    def _loss_step(self) -> bool:
        """Count losses in a row; a blocked stage goes to the upgrade or stops.

        Returns:
            True when the defeat screen was handled here ("Nâng Cấp" pressed or
            the run stopped); False lets the auto battle press "Thử Lại".
        """
        screen = self.find_any_template([DEFEAT_TITLE, VICTORY_TITLE])
        defeat = screen is not None and screen.template == DEFEAT_TITLE
        if screen is not None:
            self._field_filled = False
        if screen is not None and not defeat:
            self._losses = 0
        new_loss = defeat and not self._on_defeat
        self._on_defeat = defeat
        if not new_loss:
            return False
        self._losses += 1
        self._reinforce_pending = True
        cfg = self.settings.clone_farming
        logging.info(f"Loss {self._losses}/{cfg.blocked_stage_losses} in a row.")
        if self._losses < cfg.blocked_stage_losses:
            return False
        self._losses = 0
        if self._out_of_budget or self._launch_spent >= cfg.max_launch_bi_per_run:
            logging.warning(
                "Stage still blocked and the launch budget is used up "
                f"({self._launch_spent} bi spent in this run), stopping."
            )
            self._stop_requested = True
            return True
        logging.info("Stage blocked, opening the pinball screen to upgrade.")
        self._upgrade_pending = True
        self.tap(_DEFEAT_UPGRADE_TAP, log=False)
        return True

    def _close_popup_step(self) -> bool:
        """Close a popup with a round X in the top-right corner.

        Returns:
            True when an X was tapped.
        """
        close = self.find_any_template([POPUP_CLOSE_X], crop_regions=_CLOSE_X_REGION)
        if close is None:
            return False
        logging.info("Popup with an X, closing it.")
        self.tap(close, log=False)
        return True

    def _reinforce_step(self) -> bool:
        """After a loss, move a unit from the fullest lane into the lane that broke.

        Returns:
            True when the report was read (the next poll fights).
        """
        if not self._reinforce_pending:
            return False
        report = self.find_any_template([PREP_REPORT_ICON])
        if report is None or self.find_any_template([QUICK_DEPLOY_BUTTON]):
            return False
        self._reinforce_pending = False
        lanes = lane_elements(self.get_screenshot())
        if lanes and self._losses == 1:
            # First loss against element Zobo: deploy again with the counters.
            logging.info(f"Zobo elements per lane {lanes}, deploying the counters.")
            self.tap(self._layout.clear_field_point, log=False)
            sleep(_REPORT_SETTLE_SECONDS)
            self._fill_field()
            return True
        self.tap(report, log=False)
        sleep(_REPORT_SETTLE_SECONDS)
        broken = broken_lane_columns(self.get_screenshot())
        self.tap(_REPORT_CLOSE, log=False)
        sleep(_REPORT_SETTLE_SECONDS)
        moves = plan_reinforcement(self.get_screenshot(), broken)
        logging.info(f"Lanes broken at x {broken}, moving {len(moves)} units.")
        for source, target in moves:
            self._field_move(source, target, duration=_FILL_DRAG_SECONDS)
        return True

    def _deploy_more_step(self) -> bool:
        """Answer the "triển khai thêm N Tatari" popup: fill the field first.

        Returns:
            True when the popup was handled.
        """
        if self.find_any_template([DEPLOY_MORE_POPUP]) is None:
            return False
        if self._field_filled:
            logging.info("Field filled as far as it goes, fighting.")
            self.tap(_DEPLOY_MORE_CONFIRM, log=False)
            return True
        self._field_filled = True
        logging.info("Free field cells, filling them with tray cards.")
        self.tap(_DEPLOY_MORE_CANCEL, log=False)
        sleep(_POPUP_WAIT_SECONDS)
        placed = self._fill_field()
        logging.info(f"Put {placed} more tatari on the field, pressing Chiến Đấu.")
        self.tap(_PREP_FIGHT_TAP, log=False)
        return True

    def _fill_field(self) -> int:
        """Drag every tray card that is not on the field onto a free cell.

        A card whose element beats the Zobo of a lane goes to that lane (dropped on
        a steep cell first and moved when the lane is too far sideways); the other
        cards take the front-most free cells. Each drop is checked with the "Đã
        triển khai" counter (or the cell when the counter cannot be read) and tried
        twice; after a few cards that could not be dropped (the field may be full)
        the fill stops.
        shortcut: only the cards visible without scrolling; upgrade when the tray
        grows.

        Returns:
            The number of cards put on the field.
        """
        self._select_element(None)
        screenshot = self.get_screenshot()
        lanes = lane_elements(screenshot)
        cards = [
            (card, card_element(screenshot, card))
            for card in undeployed_cards(screenshot)
        ]
        placed = failed = 0
        for card, drop, target in plan_fill(cards, free_cells(screenshot), lanes):
            if self._drop_card(card, drop) and (
                drop is target
                or self._field_move(drop, target, duration=_FILL_DRAG_SECONDS)
            ):
                placed += 1
                continue
            failed += 1
            if failed >= _FILL_MAX_FAILED_CARDS:
                break
        return placed

    def _drop_card(self, card: Point, cell: Point) -> bool:
        """Drag a tray card onto a free cell and check that it landed.

        Returns:
            True when the counter went up (or the cell is no longer free).
        """
        for _ in range(_FILL_DRAG_ATTEMPTS):
            before = self._read_deployed_count()
            self._drag_card(card, cell, duration=_FILL_DRAG_SECONDS)
            after = self._read_deployed_count()
            if before is not None and after is not None:
                if after > before:
                    return True
            elif all(
                (c.x, c.y) != (cell.x, cell.y)
                for c in free_cells(self.get_screenshot())
            ):
                return True
            logging.warning(f"Drop on ({cell.x}, {cell.y}) did not register.")
        return False

    def _upgrade_step(self) -> bool:
        """On the pinball screen after a blocked stage: launch, then evolve.

        Returns:
            True when the upgrade ran.
        """
        if not self._upgrade_pending or self.find_any_template([CAMP_TAB]) is None:
            return False
        self._upgrade_pending = False
        if self._launch_for_level() == 0:
            self._out_of_budget = True
        self._evolve_tatari()
        return True

    def _launch_for_level(self) -> int:
        """Launch pinball until the target tatari level or the end of the budget.

        Returns:
            The bi spent.
        """
        cfg = self.settings.clone_farming
        level = self._read_level()
        if level is not None and level >= cfg.target_tatari_level:
            logging.info(f"Tatari level {level} reached the target, no launch.")
            return 0
        start = self.read_bi_balance()
        if start is None:
            logging.warning("Bi balance unreadable, no launch.")
            return 0
        budget = launch_budget(start, self._launch_spent, cfg)
        if budget <= 0:
            logging.warning(f"No launch budget left (balance {start}).")
            return 0
        logging.info(f"Tatari level {level}, launching pinball (budget {budget} bi).")
        balance = start
        while start - balance < budget:
            left = budget - (start - balance)
            short = left <= _SHORT_HOLD_BI
            hold = _SHORT_HOLD_SECONDS if short else _LAUNCH_HOLD_SECONDS
            self.hold(_LAUNCH_POINT, duration=hold, log=False)
            sleep(_SETTLE_SECONDS)
            if not self._clear_popups(CAMP_TAB):
                logging.warning("Pinball screen not back after a launch.")
                break
            read = self.read_bi_balance()
            if read is None:
                break
            balance = read
            new_level = self._read_level()
            if new_level is not None and new_level != level:
                logging.info(f"Tatari level {new_level}.")
                level = new_level
            if level is not None and level >= cfg.target_tatari_level:
                break
        spent = start - balance
        self._launch_spent += spent
        logging.info(
            f"Launched pinball for {spent} bi (balance {start} -> {balance}, "
            f"{self._launch_spent} bi in this run)."
        )
        return spent

    def _read_level(self) -> int | None:
        """Read the shared tatari level from the pinball screen ("6 1540/4000")."""
        left, top, right, bottom = _LEVEL_BOX
        crop = self.get_screenshot()[top:bottom, left:right]
        return parse_level(RapidOCRBackend().extract_text(crop))

    def _clear_popups(self, home: str) -> bool:
        """Tap through reward cards, dialogs and confirm buttons until ``home``.

        Returns:
            False when ``home`` did not show again.
        """
        for attempt in range(_POPUP_TAPS):
            if self.find_any_template([home]) is not None:
                return True
            button = self.find_any_template(_POPUP_BUTTONS)
            ring = self._raid_ring() if button is None else None
            if button is not None:
                self.tap(button, log=False)
            elif ring is not None:
                logging.info("Raid target, raiding the first ring.")
                self.tap(ring, log=False)
            elif self.find_any_template([CATCH_MACHINE]) is not None:
                self.tap(_CATCH_DROP, log=False)
                sleep(_CATCH_DROP_SECONDS)
            elif master_dialog_shown(self.get_screenshot()):
                self.tap(_DIALOG_TAP, log=False)
            else:
                self.tap(_BOTTOM_CLOSE if attempt % 2 else _TOP_TAP, log=False)
            sleep(_POPUP_WAIT_SECONDS)
        return self.find_any_template([home]) is not None

    def _raid_step(self) -> bool:
        """Raid a ring of a raid target screen left open, or close its result.

        Returns:
            True when one of them was tapped.
        """
        target = self._raid_ring() or self.find_any_template([RAID_BACK_BUTTON])
        if target is None:
            return False
        logging.info("Raid screen, tapping it.")
        self.tap(target, log=False)
        return True

    def _raid_ring(self) -> Point | None:
        """Find what to tap on a raid screen: a ring or the next box (else None)."""
        if self.find_any_template([RAID_BOXES]) is not None:
            box = _RAID_BOX_CENTRES[self._boxes_tapped % len(_RAID_BOX_CENTRES)]
            self._boxes_tapped += 1
            return box
        if self.find_any_template([RAID_TARGET]) is None:
            return None
        return find_raid_ring(self.get_screenshot())

    def _evolve_tatari(self) -> None:
        """Evolve every tatari whose card shows the green arrow, then close."""
        self.tap(_TATARI_TAB, log=False)
        sleep(_POPUP_WAIT_SECONDS)
        if self.find_any_template([TATARI_FILTER]) is None:
            return
        for _ in range(_MAX_EVOLUTIONS):
            arrow = self.find_any_template([EVOLVE_ARROW])
            if arrow is None:
                break
            logging.info("Tatari can evolve, evolving it.")
            self.tap(
                Point(arrow.x + _EVOLVE_CARD_OFFSET.x, arrow.y + _EVOLVE_CARD_OFFSET.y),
                log=False,
            )
            sleep(_POPUP_WAIT_SECONDS)
            if not self._clear_popups(TATARI_FILTER):
                return
        self.tap(_COLLECTION_CLOSE, log=False)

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


def find_raid_ring(screenshot: np.ndarray) -> Point | None:
    """Find a point inside a ring on the raid target screen.

    Rings overlap or leave the screen, so the top of the biggest cyan shape is
    taken and the point one ring radius below it is inside the top ring.

    Args:
        screenshot: A full 1080x1920 screenshot (BGR).

    Returns:
        The point to tap, or None when there is no ring.
    """
    hsv = cv2.cvtColor(screenshot, cv2.COLOR_BGR2HSV)
    mask = cv2.inRange(hsv, _RING_HSV_LOW, _RING_HSV_HIGH)
    count, labels, stats, _ = cv2.connectedComponentsWithStats(mask)
    if count < _MIN_COMPONENTS:
        return None
    biggest = 1 + int(np.argmax(stats[1:, cv2.CC_STAT_AREA]))
    if stats[biggest, cv2.CC_STAT_AREA] < _RING_MIN_AREA:
        return None
    top = int(stats[biggest, cv2.CC_STAT_TOP])
    top_xs = np.where(labels[top] == biggest)[0]
    return Point(int(top_xs.mean()), top + _RING_RADIUS)


def broken_lane_columns(
    report: np.ndarray, layout: PrepLayout = BATTLE_LAYOUT
) -> list[int]:
    """Read the lanes the enemies broke through from the battle report.

    Args:
        report: A full screenshot of the "Báo Cáo Trận Đấu" screen (BGR).
        layout: The preparation screen whose field the report shows.

    Returns:
        The field column x of each red-striped lane, left to right.
    """
    top, bottom = _REPORT_ROWS
    hsv = cv2.cvtColor(report[top:bottom], cv2.COLOR_BGR2HSV)
    hue = hsv[:, :, 0]
    red = (
        ((hue <= _RED_HUE_MAX) | (hue >= _RED_HUE_MIN))
        & (hsv[:, :, 1] > _RED_MIN_SATURATION)
        & (hsv[:, :, 2] > _RED_MIN_VALUE)
    )
    is_red = red.mean(axis=0) > _REPORT_RED_MIN_FRACTION
    middle = report.shape[1] // 2
    field_pitch = layout.field_columns_x[1] - layout.field_columns_x[0]
    columns: list[int] = []
    x = 0
    while x < len(is_red):
        if not is_red[x]:
            x += 1
            continue
        start = x
        while x < len(is_red) and is_red[x]:
            x += 1
        centre = (start + x) // 2
        field_x = middle + round((centre - middle) * field_pitch / _REPORT_LANE_PITCH)
        nearest = min(layout.field_columns_x, key=lambda c: abs(c - field_x))
        if nearest not in columns:
            columns.append(nearest)
    return columns


def field_cells(
    screenshot: np.ndarray, layout: PrepLayout = BATTLE_LAYOUT
) -> dict[tuple[int, int], bool]:
    """Read the unlocked field cells.

    Args:
        screenshot: A full 1080x1920 screenshot (BGR) of the preparation screen.
        layout: The preparation screen.

    Returns:
        (x, y) of every unlocked cell centre -> True when a unit stands on it.
    """
    half = _FREE_CELL_HALF_SIZE
    cells: dict[tuple[int, int], bool] = {}
    for y in layout.field_rows_y:
        for x in layout.field_columns_x:
            square = screenshot[y - half : y + half, x - half : x + half]
            std = float(square.std(axis=(0, 1)).mean())
            if std < _FREE_CELL_MAX_STD or std >= _UNIT_MIN_STD:
                cells[(x, y)] = std >= _UNIT_MIN_STD
    return cells


def plan_reinforcement(
    screenshot: np.ndarray,
    broken: list[int],
    layout: PrepLayout = BATTLE_LAYOUT,
) -> list[tuple[Point, Point]]:
    """Plan one move per broken lane: a unit of the fullest lane that held.

    The back-most unit of the lane with the most units (at least two, so it keeps
    one) goes to the front-most free cell of the broken lane.

    Args:
        screenshot: A full screenshot of the preparation screen (BGR).
        broken: Field column x of the lanes that broke (`broken_lane_columns`).
        layout: The preparation screen.

    Returns:
        (source cell centre, target cell centre) of each move.
    """
    cells = field_cells(screenshot, layout)
    moves: list[tuple[Point, Point]] = []
    for lane in broken:
        free = sorted(y for (x, y), unit in cells.items() if x == lane and not unit)
        units_per_lane = {
            x: sorted(y for (cx, y), unit in cells.items() if cx == x and unit)
            for x in layout.field_columns_x
            if x not in broken
        }
        donors = [
            (len(ys), x)
            for x, ys in units_per_lane.items()
            if len(ys) >= _MIN_DONOR_UNITS
        ]
        if not free or not donors:
            continue
        _, donor = max(donors)
        source_y = units_per_lane[donor][-1]
        moves.append((Point(donor, source_y), Point(lane, free[0])))
        cells[(donor, source_y)] = False
        cells[(lane, free[0])] = True
    return moves


def free_cells(
    screenshot: np.ndarray, layout: PrepLayout = BATTLE_LAYOUT
) -> list[Point]:
    """Find the empty, unlocked field cells, front row first.

    Args:
        screenshot: A full 1080x1920 screenshot (BGR) of the preparation screen.
        layout: The preparation screen.

    Returns:
        The centres of the cells that show plain grass.
    """
    half = _FREE_CELL_HALF_SIZE
    cells = []
    for y in layout.field_rows_y:
        for x in layout.field_columns_x:
            square = screenshot[y - half : y + half, x - half : x + half]
            if float(square.std(axis=(0, 1)).mean()) < _FREE_CELL_MAX_STD:
                cells.append(Point(x, y))
    return cells


def undeployed_cards(
    screenshot: np.ndarray, layout: PrepLayout = BATTLE_LAYOUT
) -> list[Point]:
    """Find the whole tray cards that are not on the field yet.

    Args:
        screenshot: A full 1080x1920 screenshot (BGR) of the preparation screen.
        layout: The preparation screen.

    Returns:
        The card centres, row by row, left to right.
    """
    cards = []
    for row_y in layout.tray_rows_y:
        for left_x in find_card_lefts(screenshot, layout):
            center = Point(left_x + layout.card_size[0] // 2, row_y)
            left, top, right, bottom = card_box(center, layout)
            crop = screenshot[top:bottom, left:right]
            if float(crop.mean()) < _EMPTY_SLOT_MIN_MEAN and not is_deployed(crop):
                cards.append(center)
    return cards


def lane_elements(
    screenshot: np.ndarray, layout: PrepLayout = BATTLE_LAYOUT
) -> dict[int, str]:
    """Read the element of the Zobo of each lane from the enemy panel.

    Args:
        screenshot: A full screenshot of the preparation screen (BGR).
        layout: The preparation screen.

    Returns:
        Field column x -> element of the first element badge of that lane; lanes
        with plain Zobo only are left out.
    """
    half = _BADGE_HALF
    unlocked = {x for x, _ in field_cells(screenshot, layout)}
    lanes: dict[int, str] = {}
    for x in sorted(unlocked):
        bx = x + _BADGE_OFFSET_X
        for y in _BADGE_ROWS_Y:
            element = classify_element(
                screenshot[y - half : y + half, bx - half : bx + half]
            )
            if element is not None:
                lanes[x] = element
                break
    return lanes


def card_element(screenshot: np.ndarray, card: Point) -> str | None:
    """Read the element of a tray card from its icon colour."""
    left, top, _, _ = card_box(card)
    icon_left, icon_top, icon_right, icon_bottom = ELEMENT_ICON_BOX
    return classify_element(
        screenshot[
            top + icon_top : top + icon_bottom, left + icon_left : left + icon_right
        ]
    )


def plan_fill(
    cards: list[tuple[Point, str | None]],
    cells: list[Point],
    lanes: dict[int, str],
) -> list[tuple[Point, Point, Point]]:
    """Plan where each tray card goes: its counter lane first, else the front.

    Args:
        cards: Tray card centres with their element.
        cells: Free cells, front row first.
        lanes: Lane x -> element of its Zobo (`lane_elements`).

    Returns:
        (card, cell to drop it on, cell it must end on) per card that fits; the
        drop cell is the target unless the target is too far sideways.
    """
    cells = list(cells)
    beaten = {COUNTER_OF[element]: x for x, element in lanes.items()}

    def lane_of(card: tuple[Point, str | None]) -> int | None:
        return beaten.get(card[1] or "")

    plan: list[tuple[Point, Point, Point]] = []
    for card, element in sorted(cards, key=lambda c: lane_of(c) is None):
        lane = lane_of((card, element))
        steep = [c for c in cells if is_steep(card, c)]
        in_lane = [c for c in cells if c.x == lane]
        target = in_lane[0] if in_lane else (steep[0] if steep else None)
        if target is None:
            continue
        if is_steep(card, target):
            drop = target
        else:
            drop = next((c for c in steep if c is not target), None)
            if drop is None:
                continue
        # Point == is always True in this repo: remove by identity.
        cells = [c for c in cells if c is not target]
        plan.append((card, drop, target))
    return plan


def is_steep(card: Point, cell: Point) -> bool:
    """Whether a drag from a tray card to a cell lifts the card (not a scroll)."""
    return abs(cell.x - card.x) <= DRAG_MAX_RATIO * abs(cell.y - card.y)


def launch_budget(balance: int, spent: int, cfg: CloneFarmingSettings) -> int:
    """Bi that one upgrade may spend on launches.

    Args:
        balance: Bi balance now.
        spent: Bi already spent on launches in this run.
        cfg: Clone Farming settings (per-upgrade cap, per-run cap, floor).

    Returns:
        The budget, 0 when nothing may be spent.
    """
    return max(
        0,
        min(
            cfg.max_launch_bi_per_block,
            cfg.max_launch_bi_per_run - spent,
            balance - cfg.min_bi_balance,
        ),
    )


def parse_level(text: str) -> int | None:
    """Get the tatari level from the OCR text of the level badge and exp bar.

    Args:
        text: OCR text, like "6 1540/4000".

    Returns:
        The level, or None when the text does not show it.
    """
    match = _LEVEL_PATTERN.search(text)
    return int(match.group(1)) if match else None


def parse_bi_balance(text: str) -> int | None:
    """Get the balance from the OCR text of the pinball counter ("150/180").

    Args:
        text: OCR text of the counter.

    Returns:
        The number before the slash, or None when there is none.
    """
    match = _BI_BALANCE_PATTERN.search(text)
    return int(match.group(1)) if match else None
