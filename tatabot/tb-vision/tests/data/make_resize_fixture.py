"""Write ``resize.json``: ``cv2.resize`` (default INTER_LINEAR) outputs on uint8 BGR.

Read-only one-off; run from ``src-tauri/``:
``uv run python ../tatabot/tb-vision/tests/data/make_resize_fixture.py``.
Small cases store every output byte; the golden-crop cases (the sizes the OCR
detector really uses) store the FNV-1a 64 hash of the output bytes.
"""

import json
from pathlib import Path

import cv2
import numpy as np

HERE = Path(__file__).resolve().parent
CROPS = HERE.parents[2] / "golden" / "data" / "crops"
FNV_OFFSET = 0xCBF29CE484222325
FNV_PRIME = 0x100000001B3
MASK = (1 << 64) - 1

# (src w, src h, dst w, dst h)
SMALL = [
    (23, 17, 61, 45),  # upscale, non-integer
    (37, 29, 13, 11),  # downscale
    (40, 20, 20, 10),  # exact 1/2: cv2 switches to INTER_AREA
    (9, 7, 9, 7),  # identity
    (5, 4, 64, 3),  # mixed: x up, y down
    (31, 3, 7, 48),  # mixed: x down, y up
    (60, 20, 160, 48),  # rec-like
    (1, 1, 4, 3),  # single pixel
]
# golden crops resized as the detector does (limit_side_len 736, multiple of 32)
CROP_CASES = [
    ("counter__prep_screen_cleared.png", 2464, 736),
    ("stage_label__prep_screen_cleared.png", 1792, 736),
    ("view_stage__stage_map_screen.png", 2304, 736),
]


def fnv1a64(data: bytes) -> int:
    """FNV-1a 64-bit hash of ``data``."""
    h = FNV_OFFSET
    for byte in data:
        h = ((h ^ byte) * FNV_PRIME) & MASK
    return h


def main() -> None:
    """Write the fixture."""
    rng = np.random.default_rng(20261202)
    small = []
    for sw, sh, dw, dh in SMALL:
        src = rng.integers(0, 256, size=(sh, sw, 3), dtype=np.uint8)
        dst = cv2.resize(src, (dw, dh))
        small.append(
            {
                "src_w": sw,
                "src_h": sh,
                "src": src.reshape(-1).tolist(),
                "dst_w": dw,
                "dst_h": dh,
                "dst": dst.reshape(-1).tolist(),
            }
        )
    crops = []
    for name, dw, dh in CROP_CASES:
        src = cv2.imread(str(CROPS / name), cv2.IMREAD_COLOR)
        dst = np.ascontiguousarray(cv2.resize(src, (dw, dh)))
        crops.append(
            {"crop": name, "dst_w": dw, "dst_h": dh, "fnv1a64": fnv1a64(dst.tobytes())}
        )
    out = {"opencv": cv2.__version__, "small": small, "crops": crops}
    (HERE / "resize.json").write_text(json.dumps(out) + "\n", encoding="utf-8")
    print(f"{len(small)} small + {len(crops)} crop cases, cv2 {cv2.__version__}")


if __name__ == "__main__":
    main()
