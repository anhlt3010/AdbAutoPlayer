"""Write ``morph.json``: OpenCV rectangle dilation and connected components.

Read-only one-off; run from ``src-tauri/``:
``uv run python ../tatabot/tb-vision/tests/data/make_morph_fixture.py``.
Masks are hex strings of uint8 bytes (0 or 1). Dilation uses a rectangle kernel
from ``cv2.getStructuringElement`` as the rally card finder does; the components
are the 8-connected ones of ``cv2.connectedComponentsWithStats``, background left
out, as (left, top, width, height, area) in OpenCV's label order.
"""

import json
from pathlib import Path

import cv2
import numpy as np

HERE = Path(__file__).resolve().parent
CASES = [
    (60, 45, 25, 0.01),
    (60, 45, 3, 0.05),
    (41, 37, 4, 0.03),
    (33, 50, 1, 0.2),
    (80, 64, 7, 0.4),
    (20, 18, 25, 0.02),
    (90, 70, 25, 0.004),
    (240, 180, 25, 0.0003),
    (300, 200, 25, 0.0002),
    (64, 48, 2, 0.1),
]
SCREENS = HERE.parents[2] / "golden" / "data" / "screens"
RALLY_SCREENS = [f"rally-{n}.png" for n in range(1, 12)]
HUE = (85, 100)
MIN_SATURATION, MIN_VALUE = 170, 230
MAP_TOP, MAP_BOTTOM = 110, 1780
JOIN_SIZE = 25


def hexed(array: np.ndarray) -> str:
    """Hex string of the C-order bytes of a uint8 array."""
    return np.ascontiguousarray(array).tobytes().hex()


def case(rng: np.random.Generator, width: int, height: int, size: int, p: float):
    """One random mask with its dilation and the components of both."""
    mask = (rng.random((height, width)) < p).astype(np.uint8)
    kernel = cv2.getStructuringElement(cv2.MORPH_RECT, (size, size))
    dilated = cv2.dilate(mask, kernel)
    return {
        "width": width,
        "height": height,
        "size": size,
        "mask": hexed(mask),
        "dilated": hexed(dilated),
        "mask_components": components(mask),
        "dilated_components": components(dilated),
    }


def components(mask: np.ndarray) -> list[list[int]]:
    """Stats of the 8-connected components, background left out."""
    _, _, stats, _ = cv2.connectedComponentsWithStats(mask)
    return [[int(v) for v in row] for row in stats[1:]]


def screen_case(name: str) -> dict:
    """Components of the dilated cyan title mask of a real screen."""
    image = cv2.imread(str(SCREENS / name))
    hsv = cv2.cvtColor(image, cv2.COLOR_BGR2HSV)
    hue, saturation, value = hsv[..., 0], hsv[..., 1], hsv[..., 2]
    mask = (
        (hue >= HUE[0])
        & (hue <= HUE[1])
        & (saturation >= MIN_SATURATION)
        & (value >= MIN_VALUE)
    ).astype(np.uint8)
    mask[:MAP_TOP] = 0
    mask[MAP_BOTTOM:] = 0
    kernel = cv2.getStructuringElement(cv2.MORPH_RECT, (JOIN_SIZE, JOIN_SIZE))
    dilated = cv2.dilate(mask, kernel)
    return {
        "screen": name,
        "mask_pixels": int(mask.sum()),
        "dilated_pixels": int(dilated.sum()),
        "dilated_components": components(dilated),
    }


def main() -> None:
    """Write the fixture."""
    rng = np.random.default_rng(20261203)
    out = {
        "opencv": cv2.__version__,
        "cases": [case(rng, *spec) for spec in CASES],
        "screens": [screen_case(name) for name in RALLY_SCREENS],
    }
    (HERE / "morph.json").write_text(json.dumps(out) + "\n", encoding="utf-8")
    print(len(out["cases"]), cv2.__version__)


if __name__ == "__main__":
    main()
