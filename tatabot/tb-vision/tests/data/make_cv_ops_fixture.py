"""Write ``cv_ops.json``: OpenCV outputs of the operations the card recognizer uses.

Read-only one-off; run from ``src-tauri/``:
``uv run python ../tatabot/tb-vision/tests/data/make_cv_ops_fixture.py``.
Pixel buffers are hex strings (uint8) or lists (float32). Before writing, the
integer BGR to HSV formula is checked against ``cv2.cvtColor`` on all 2**24
colours; the fixture keeps a sample of them.
"""

import json
from pathlib import Path

import cv2
import numpy as np

HERE = Path(__file__).resolve().parent
HSV_SHIFT = 12
HUE_RANGE = 180
HSV_SAMPLES = 4000
AREA_U8 = [
    (23, 17, 3, 7, 5),
    (40, 30, 4, 20, 15),
    (40, 30, 3, 20, 15),
    (36, 27, 3, 12, 9),
    (37, 27, 3, 12, 9),
    (65, 49, 3, 16, 12),
    (25, 35, 4, 10, 14),
    (30, 22, 4, 13, 9),
    (20, 19, 4, 25, 24),
    (25, 14, 4, 30, 17),
    (25, 20, 4, 30, 15),
    (30, 31, 4, 30, 20),
    (31, 30, 4, 20, 30),
]
AREA_F32 = [(60, 42, 30, 21), (23, 17, 7, 5), (24, 18, 8, 6)]
MATCH_F32 = [(50, 40, 13, 11), (30, 26, 20, 18), (70, 60, 30, 25)]
MATCH_MASKED = [(25, 20, 9, 7), (60, 41, 27, 12), (43, 32, 40, 30)]
FLOOD = [(40, 30, 14, 4, "shape"), (37, 29, 14, 4, "noise"), (30, 30, 3, 2, "noise")]
BORDERS = [(5, 4, 2, 2, 3, 3), (7, 3, 1, 0, 0, 4), (3, 3, 0, 0, 0, 0)]


def hsv_formula(bgr: np.ndarray) -> np.ndarray:
    """OpenCV's integer BGR to HSV (hue 0-179), vectorized."""
    sdiv = np.zeros(256, np.int64)
    hdiv = np.zeros(256, np.int64)
    for i in range(1, 256):
        sdiv[i] = round((255 << HSV_SHIFT) / (1.0 * i))
        hdiv[i] = round((HUE_RANGE << HSV_SHIFT) / (6.0 * i))
    b = bgr[..., 0].astype(np.int64)
    g = bgr[..., 1].astype(np.int64)
    r = bgr[..., 2].astype(np.int64)
    v = np.maximum(np.maximum(b, g), r)
    vmin = np.minimum(np.minimum(b, g), r)
    diff = v - vmin
    half = 1 << (HSV_SHIFT - 1)
    s = (diff * sdiv[v] + half) >> HSV_SHIFT
    h = np.where(v == r, g - b, np.where(v == g, b - r + 2 * diff, r - g + 4 * diff))
    h = (h * hdiv[diff] + half) >> HSV_SHIFT
    h = np.where(h < 0, h + HUE_RANGE, h)
    return np.stack([np.clip(h, 0, 255), s, v], axis=-1).astype(np.uint8)


def check_hsv_exhaustively() -> None:
    """Assert the formula equals cv2.cvtColor for every colour."""
    codes = np.arange(1 << 24, dtype=np.uint32)
    bgr = np.stack(
        [codes & 255, (codes >> 8) & 255, (codes >> 16) & 255], axis=-1
    ).astype(np.uint8)
    bgr = bgr.reshape(4096, 4096, 3)
    expected = cv2.cvtColor(bgr, cv2.COLOR_BGR2HSV)
    got = hsv_formula(bgr)
    mismatches = int((expected != got).any(axis=-1).sum())
    if mismatches:
        raise SystemExit(f"HSV formula differs from cv2 on {mismatches} colours")


def hexed(array: np.ndarray) -> str:
    """Hex string of the C-order bytes of a uint8 array."""
    return np.ascontiguousarray(array).tobytes().hex()


def floats(array: np.ndarray) -> list[float | None]:
    """Float list of an array, None for NaN or infinity."""
    return [float(x) if np.isfinite(x) else None for x in array.reshape(-1)]


def hsv_cases(rng: np.random.Generator) -> dict:
    """A sample of colours with their HSV."""
    sample = rng.integers(0, 256, size=(HSV_SAMPLES, 3), dtype=np.uint8)
    grays = np.repeat(np.arange(256, dtype=np.uint8)[:, None], 3, axis=1)
    edges = np.array(
        [[0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 0, 255], [1, 0, 0], [0, 1, 1]],
        np.uint8,
    )
    bgr = np.concatenate([sample, grays, edges]).reshape(1, -1, 3)
    return {"bgr": hexed(bgr), "hsv": hexed(cv2.cvtColor(bgr, cv2.COLOR_BGR2HSV))}


def area_cases(rng: np.random.Generator) -> tuple[list[dict], list[dict]]:
    """INTER_AREA on uint8 (1-4 channels) and float32 single channel."""
    u8 = []
    for sw, sh, cn, dw, dh in AREA_U8:
        src = rng.integers(0, 256, size=(sh, sw, cn), dtype=np.uint8)
        dst = cv2.resize(src, (dw, dh), interpolation=cv2.INTER_AREA)
        u8.append(
            {
                "src_w": sw,
                "src_h": sh,
                "channels": cn,
                "src": hexed(src),
                "dst_w": dw,
                "dst_h": dh,
                "dst": hexed(dst),
            }
        )
    f32 = []
    for sw, sh, dw, dh in AREA_F32:
        src = (rng.integers(0, 9, size=(sh, sw)) / 8).astype(np.float32)
        dst = cv2.resize(src, (dw, dh), interpolation=cv2.INTER_AREA)
        f32.append(
            {
                "src_w": sw,
                "src_h": sh,
                "src": floats(src),
                "dst_w": dw,
                "dst_h": dh,
                "dst": floats(dst),
            }
        )
    return u8, f32


def match_f32_cases(rng: np.random.Generator) -> list[dict]:
    """TM_CCOEFF_NORMED on float32 single-channel images padded with zeros."""
    cases = []
    for bw, bh, tw, th in MATCH_F32:
        base = (rng.integers(0, 5, size=(bh, bw)) / 4).astype(np.float32)
        base[: bh // 3] = 0
        base[:, : bw // 4] = 0
        tpl = (rng.integers(0, 5, size=(th, tw)) / 4).astype(np.float32)
        tpl[: th // 2, : tw // 2] = 0
        scores = cv2.matchTemplate(base, tpl, cv2.TM_CCOEFF_NORMED)
        cases.append(
            {
                "base_w": bw,
                "base_h": bh,
                "base": floats(base),
                "tpl_w": tw,
                "tpl_h": th,
                "tpl": floats(tpl),
                "scores": floats(scores),
            }
        )
    return cases


def masked_cases(rng: np.random.Generator) -> list[dict]:
    """Masked TM_CCOEFF_NORMED on uint8 BGR with a binary mask (as the bot calls it)."""
    cases = []
    for bw, bh, tw, th in MATCH_MASKED:
        inner = rng.integers(0, 256, size=(bh - th // 2 * 2, bw - tw // 2 * 2, 3))
        inner = cv2.GaussianBlur(inner.astype(np.uint8), (5, 5), 0)
        base = cv2.copyMakeBorder(
            inner, th // 2, th // 2, tw // 2, tw // 2, cv2.BORDER_REPLICATE
        )
        tpl = rng.integers(0, 256, size=(th, tw, 3), dtype=np.uint8)
        yy, xx = np.mgrid[0:th, 0:tw]
        mask = (
            (yy - th / 2) ** 2 / (th / 2) ** 2 + (xx - tw / 2) ** 2 / (tw / 2) ** 2
        ) < 1
        mask3 = cv2.merge([mask.astype(np.uint8) * 255] * 3)
        scores = cv2.matchTemplate(base, tpl, cv2.TM_CCOEFF_NORMED, mask=mask3)
        cases.append(
            {
                "base_w": base.shape[1],
                "base_h": base.shape[0],
                "base": hexed(base),
                "tpl_w": tw,
                "tpl_h": th,
                "tpl": hexed(tpl),
                "mask": hexed(mask.astype(np.uint8)),
                "scores": floats(scores),
            }
        )
    return cases


def flood_cases(rng: np.random.Generator) -> list[dict]:
    """Mask-only 4-connected floating-range floodFill from border seeds."""
    cases = []
    for width, height, tolerance, step, kind in FLOOD:
        if kind == "shape":
            yy, xx = np.mgrid[0:height, 0:width]
            image = np.stack(
                [100 + xx * 2, 150 + yy, 200 - xx - yy], axis=-1
            ) + rng.integers(-3, 4, size=(height, width, 3))
            ring = np.abs(np.hypot(yy - height / 2, xx - width / 2) - 9) < 1.5
            image[ring] = (20, 20, 20)
            image = np.clip(image, 0, 255).astype(np.uint8)
        else:
            image = rng.integers(100, 100 + 4 * tolerance, size=(height, width, 3))
            image = image.astype(np.uint8)
        mask = np.zeros((height + 2, width + 2), np.uint8)
        flags = 4 | cv2.FLOODFILL_MASK_ONLY | (255 << 8)
        seeds = [(x, 0) for x in range(0, width, step)]
        seeds += [(x, height - 1) for x in range(0, width, step)]
        seeds += [(0, y) for y in range(0, height, step)]
        seeds += [(width - 1, y) for y in range(0, height, step)]
        bounds = (tolerance,) * 3
        work = image.copy()
        for x, y in seeds:
            if mask[y + 1, x + 1] == 0:
                cv2.floodFill(work, mask, (x, y), (0, 0, 0), bounds, bounds, flags)
        cases.append(
            {
                "width": width,
                "height": height,
                "image": hexed(image),
                "tolerance": tolerance,
                "seeds": [list(seed) for seed in seeds],
                "mask": hexed(mask),
            }
        )
    return cases


def border_cases(rng: np.random.Generator) -> list[dict]:
    """copyMakeBorder, replicate and constant zero."""
    cases = []
    for width, height, top, bottom, left, right in BORDERS:
        src = rng.integers(0, 256, size=(height, width, 3), dtype=np.uint8)
        cases.append(
            {
                "width": width,
                "height": height,
                "src": hexed(src),
                "pad": [top, bottom, left, right],
                "replicate": hexed(
                    cv2.copyMakeBorder(
                        src, top, bottom, left, right, cv2.BORDER_REPLICATE
                    )
                ),
                "constant": hexed(
                    cv2.copyMakeBorder(
                        src, top, bottom, left, right, cv2.BORDER_CONSTANT, value=0
                    )
                ),
            }
        )
    return cases


def main() -> None:
    """Write the fixture."""
    check_hsv_exhaustively()
    rng = np.random.default_rng(20261202)
    area_u8, area_f32 = area_cases(rng)
    out = {
        "opencv": cv2.__version__,
        "hsv": hsv_cases(rng),
        "area_u8": area_u8,
        "area_f32": area_f32,
        "match_f32": match_f32_cases(rng),
        "match_masked": masked_cases(rng),
        "flood": flood_cases(rng),
        "border": border_cases(rng),
    }
    (HERE / "cv_ops.json").write_text(json.dumps(out) + "\n", encoding="utf-8")
    print({k: len(v) for k, v in out.items() if isinstance(v, list)}, cv2.__version__)


if __name__ == "__main__":
    main()
