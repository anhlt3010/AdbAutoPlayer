"""Tests for the Zobo Hunt templates.

The sample screens are real 1080x1920 captures (`data/zobo-N.png`):
1 start screen on Vienzobo (only "<"), 2 start screen on Ostenzobo (both
arrows), 3 a room on the Trozobo arena, 4 a room on Nicozobo, 5 a room on
Carthazobo (arena 2) with both buff icons.
"""

from pathlib import Path

import cv2
import numpy as np
import pytest
from adb_auto_player.games.clash_of_critters import zobo_hunt
from adb_auto_player.models.geometry import Point

DATA = Path(__file__).parent / "data"
TEMPLATES = (
    Path(__file__).parents[3] / "adb_auto_player/games/clash_of_critters/templates"
)
THRESHOLD = 0.9  # the default of the template matcher

ARENA_NEXT = "zobo_hunt_arena_next.png"
ARENA_PREV = "zobo_hunt_arena_prev.png"
TITLE_VIENZOBO = "zobo_hunt_title_vienzobo.png"
ARENA_CLOSE = "zobo_hunt_arena_close.png"
START_BUTTON = "zobo_hunt_start_button.png"


def _screen(number: int) -> np.ndarray:
    image = cv2.imread(str(DATA / f"zobo-{number}.png"))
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
        (TITLE_VIENZOBO, 1),
        (ARENA_NEXT, 2),
        (ARENA_PREV, 1),
        (ARENA_PREV, 2),
        (ARENA_CLOSE, 3),
        (ARENA_CLOSE, 4),
        (START_BUTTON, 1),
        (START_BUTTON, 2),
    ],
)
def test_template_matches_its_screen(template: str, screen: int) -> None:
    assert _score(template, screen) >= THRESHOLD


@pytest.mark.parametrize(
    ("template", "screen"),
    [
        (TITLE_VIENZOBO, 2),
        (ARENA_NEXT, 1),
        (START_BUTTON, 3),
        (START_BUTTON, 4),
    ],
)
def test_template_does_not_match_other_screens(template: str, screen: int) -> None:
    assert _score(template, screen) < THRESHOLD


RAGE_BUTTON = "zobo_hunt_rage_button.png"
TARGET_LOCK_BUTTON = "zobo_hunt_target_lock_button.png"
ROOM_CAPTURE = 5  # in-room capture with both buff icons visible


@pytest.mark.parametrize(
    ("template", "point"),
    [
        (RAGE_BUTTON, zobo_hunt._RAGE_POINT),
        (TARGET_LOCK_BUTTON, zobo_hunt._TARGET_LOCK_POINT),
    ],
)
def test_buff_points_lie_inside_the_template_matches_on_the_room_capture(
    template: str, point: Point
) -> None:
    image = cv2.imread(str(TEMPLATES / template))
    assert image is not None, template
    result = cv2.matchTemplate(_screen(ROOM_CAPTURE), image, cv2.TM_CCOEFF_NORMED)
    _, score, _, (left, top) = cv2.minMaxLoc(result)
    height, width = image.shape[:2]
    assert score >= THRESHOLD
    assert left <= point.x < left + width
    assert top <= point.y < top + height
