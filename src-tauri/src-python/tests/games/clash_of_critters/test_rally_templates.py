"""Tests for the templates and the card finder of the auto rally.

The sample screens are real 1080x1920 captures (`data/rally-N.png`):
1 pinball with the megaphone, 2-4 hunt map, 5 join screen, 6 "Chờ chấp thuận".
"""

from pathlib import Path

import cv2
import numpy as np
import pytest
from adb_auto_player.games.clash_of_critters.rally import (
    RALLY_CONFIRM_BUTTON,
    RALLY_CONFIRM_THRESHOLD,
    RALLY_JOIN_BUTTON,
    RALLY_LIST_JOIN_BUTTON,
    RALLY_LIST_TITLE,
    RALLY_MAP_CLOSE,
    RALLY_MEGAPHONE,
    RALLY_PENDING_BUTTON,
    RALLY_STATUS_FULL,
    RALLY_STATUS_JOINED,
    RALLY_STATUS_WAITING,
    confirm_button_shown,
    find_card_titles,
)

DATA = Path(__file__).parent / "data"
TEMPLATES = (
    Path(__file__).parents[3] / "adb_auto_player/games/clash_of_critters/templates"
)
THRESHOLD = 0.9  # the default of the template matcher


def _screen(number: int) -> np.ndarray:
    image = cv2.imread(str(DATA / f"rally-{number}.png"))
    assert image is not None
    return image


def _score(template: str, number: int) -> float:
    image = cv2.imread(str(TEMPLATES / template))
    assert image is not None, template
    result = cv2.matchTemplate(_screen(number), image, cv2.TM_CCOEFF_NORMED)
    return float(result.max())


@pytest.mark.parametrize(
    ("template", "screen"),
    [
        (RALLY_MEGAPHONE, 1),
        (RALLY_MAP_CLOSE, 2),
        (RALLY_MAP_CLOSE, 3),
        (RALLY_MAP_CLOSE, 4),
        (RALLY_STATUS_FULL, 3),
        (RALLY_STATUS_JOINED, 4),
        (RALLY_STATUS_WAITING, 4),
        (RALLY_JOIN_BUTTON, 5),
        (RALLY_PENDING_BUTTON, 6),
        (RALLY_LIST_TITLE, 7),
        (RALLY_LIST_TITLE, 8),
        (RALLY_LIST_JOIN_BUTTON, 7),
        (RALLY_CONFIRM_BUTTON, 9),
    ],
)
def test_template_matches_its_screen(template: str, screen: int) -> None:
    assert _score(template, screen) >= THRESHOLD


@pytest.mark.parametrize(
    ("template", "screen"),
    [
        (RALLY_MEGAPHONE, 2),  # the map has no megaphone
        (RALLY_MAP_CLOSE, 1),  # nor the pinball screen an X
        (RALLY_MAP_CLOSE, 5),
        (RALLY_STATUS_FULL, 4),
        (RALLY_STATUS_JOINED, 3),
        (RALLY_STATUS_WAITING, 3),
        (RALLY_JOIN_BUTTON, 6),
        (RALLY_PENDING_BUTTON, 5),
        (RALLY_LIST_TITLE, 5),
        (RALLY_LIST_JOIN_BUTTON, 5),
        (RALLY_LIST_JOIN_BUTTON, 8),  # all joined: grey buttons
        (RALLY_CONFIRM_BUTTON, 7),
    ],
)
def test_template_does_not_match_other_screens(template: str, screen: int) -> None:
    assert _score(template, screen) < THRESHOLD


@pytest.mark.parametrize(
    ("screen", "count"),
    [(1, 0), (2, 1), (3, 2), (4, 2), (5, 0), (6, 0)],
)
def test_find_card_titles_counts_the_cards(screen: int, count: int) -> None:
    assert len(find_card_titles(_screen(screen))) == count


def test_find_card_titles_boxes_sit_on_the_titles() -> None:
    # rally-4: "Đang chờ" card near (595, 375), "Đã tham gia" card near (675, 1115).
    boxes = sorted(find_card_titles(_screen(4)), key=lambda box: box[1])
    centres = [(x + w // 2, y + h // 2) for x, y, w, h in boxes]
    assert abs(centres[0][0] - 595) < 30
    assert abs(centres[0][1] - 375) < 40
    assert abs(centres[1][0] - 675) < 30
    assert abs(centres[1][1] - 1115) < 40


def test_list_join_button_matches_both_rows_of_rally_7() -> None:
    image = cv2.imread(str(TEMPLATES / RALLY_LIST_JOIN_BUTTON))
    result = cv2.matchTemplate(_screen(7), image, cv2.TM_CCOEFF_NORMED)
    ys = sorted({int(y) // 100 for y in np.where(result >= THRESHOLD)[0]})
    assert ys == [6, 10]


def test_confirm_template_matches_the_popup_with_confetti_over_the_text() -> None:
    # rally-10: pink confetti hides a letter, the score stays under the default.
    score = _score(RALLY_CONFIRM_BUTTON, 10)
    assert RALLY_CONFIRM_THRESHOLD.value <= score < THRESHOLD


@pytest.mark.parametrize("screen", [9, 10])
def test_confirm_button_shown_on_the_popup(screen: int) -> None:
    assert confirm_button_shown(_screen(screen))


@pytest.mark.parametrize("screen", [1, 2, 3, 4, 5, 6, 7, 8])
def test_confirm_button_not_shown_on_other_screens(screen: int) -> None:
    assert not confirm_button_shown(_screen(screen))
