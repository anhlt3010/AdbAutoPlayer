"""Write ``cv.json``: OpenCV / pyclipper / shapely outputs for ``tb_ocr::cv`` parity.

Read-only one-off; run from ``src-tauri/``:
``uv run python ../tatabot/tb-ocr/tests/data/make_cv_fixture.py``.
"""

import json
from pathlib import Path

import cv2
import numpy as np
import pyclipper
from rapidocr.ch_ppocr_det.utils import DBPostProcess
from rapidocr.utils.process_img import get_rotate_crop_image

HERE = Path(__file__).resolve().parent
CROP = (
    HERE.parents[2] / "golden" / "data" / "crops" / "counter__prep_screen_cleared.png"
)


def blob_mask(rng: np.random.Generator, w: int, h: int) -> np.ndarray:
    """Random blobs, holes and edge-touching shapes."""
    mask = np.zeros((h, w), np.uint8)
    for _ in range(rng.integers(2, 6)):
        cx, cy = rng.integers(0, w), rng.integers(0, h)
        ax, ay = rng.integers(1, 12), rng.integers(1, 8)
        cv2.ellipse(
            mask,
            (int(cx), int(cy)),
            (int(ax), int(ay)),
            float(rng.integers(0, 180)),
            0,
            360,
            255,
            -1,
        )
    for _ in range(rng.integers(0, 3)):
        cx, cy = rng.integers(0, w), rng.integers(0, h)
        cv2.circle(mask, (int(cx), int(cy)), int(rng.integers(1, 4)), 0, -1)
    noise = rng.random((h, w)) < 0.01
    mask[noise] = 255
    return mask


def poly_cases() -> list[dict]:
    """``box_score_fast`` as rapidocr runs it: fillPoly mask and masked mean."""
    rng = np.random.default_rng(7)
    cases = []
    quads = [
        [[0.4, 0.2], [9.7, 0.9], [9.1, 2.6], [-0.3, 1.8]],
        [[2.0, 2.0], [3.0, 2.0], [3.0, 3.0], [2.0, 3.0]],
        [[1.5, 1.5], [1.5, 1.5], [1.5, 1.5], [1.5, 1.5]],
    ]
    for _ in range(40):
        cx, cy = rng.uniform(-2, 30), rng.uniform(-2, 20)
        w, h = rng.uniform(0.5, 25), rng.uniform(0.5, 8)
        rect = ((cx, cy), (w, h), rng.uniform(-90, 0))
        quads.append(cv2.boxPoints(rect).tolist())
    for q in quads:
        box = np.array(q, np.float32)
        h, w = 22, 34
        pred = rng.random((h, w)).astype(np.float32)
        b = box.copy()
        xmin = np.clip(np.floor(b[:, 0].min()).astype(np.int32), 0, w - 1)
        xmax = np.clip(np.ceil(b[:, 0].max()).astype(np.int32), 0, w - 1)
        ymin = np.clip(np.floor(b[:, 1].min()).astype(np.int32), 0, h - 1)
        ymax = np.clip(np.ceil(b[:, 1].max()).astype(np.int32), 0, h - 1)
        mask = np.zeros((ymax - ymin + 1, xmax - xmin + 1), dtype=np.uint8)
        b[:, 0] = b[:, 0] - xmin
        b[:, 1] = b[:, 1] - ymin
        cv2.fillPoly(mask, b.reshape(1, -1, 2).astype(np.int32), 1)
        score = DBPostProcess.box_score_fast(pred, box)
        cases.append(
            {
                "quad": box.tolist(),
                "pred": pred.reshape(-1).tolist(),
                "w": w,
                "h": h,
                "poly": b.astype(np.int32).tolist(),
                "mask_w": int(mask.shape[1]),
                "mask_h": int(mask.shape[0]),
                "mask": mask.reshape(-1).tolist(),
                "score": float(score),
            }
        )
    return cases


def main() -> None:
    """Write the fixture."""
    rng = np.random.default_rng(20261202)
    post = DBPostProcess(unclip_ratio=1.6)
    masks = []
    for _ in range(12):
        w, h = int(rng.integers(20, 60)), int(rng.integers(15, 40))
        mask = blob_mask(rng, w, h)
        contours, _ = cv2.findContours(mask, cv2.RETR_LIST, cv2.CHAIN_APPROX_SIMPLE)
        cases = []
        for c in contours:
            rect = cv2.minAreaRect(c)
            box, sside = post.get_mini_boxes(c)
            case = {
                "contour": c.reshape(-1, 2).tolist(),
                "rect": [*rect[0], *rect[1], rect[2]],
                "box_points": cv2.boxPoints(rect).tolist(),
                "mini_box": box.tolist(),
                "sside": float(sside),
            }
            if sside >= 1:
                dist = float(
                    __import__("shapely").geometry.Polygon(box).area
                    * 1.6
                    / __import__("shapely").geometry.Polygon(box).length
                )
                off = pyclipper.PyclipperOffset()
                off.AddPath(box, pyclipper.JT_ROUND, pyclipper.ET_CLOSEDPOLYGON)
                expanded = np.array(off.Execute(dist)).reshape((-1, 1, 2))
                box2, sside2 = post.get_mini_boxes(expanded)
                case |= {
                    "distance": dist,
                    "mini_box2": box2.tolist(),
                    "sside2": float(sside2),
                }
            cases.append(case)
        masks.append(
            {
                "w": w,
                "h": h,
                "mask": (mask > 0).astype(int).reshape(-1).tolist(),
                "contours": cases,
            }
        )
    img = cv2.imread(str(CROP), cv2.IMREAD_COLOR)
    crops = []
    for quad in (
        [[0, 1], [85, 2], [84, 59], [0, 59]],
        [[64, 4], [177, 0], [180, 59], [67, 59]],
        [[10, 10], [120, 10], [120, 40], [10, 40]],
        [[5, 30], [60, 2], [70, 20], [15, 50]],
    ):
        pts = np.array(quad, np.float32)
        out = get_rotate_crop_image(img, pts.copy())
        crops.append(
            {
                "quad": quad,
                "w": out.shape[1],
                "h": out.shape[0],
                "data": out.reshape(-1).tolist(),
            }
        )
    out = {
        "opencv": cv2.__version__,
        "masks": masks,
        "crops": crops,
        "polys": poly_cases(),
    }
    (HERE / "cv.json").write_text(json.dumps(out) + "\n", encoding="utf-8")
    print(
        len(masks),
        "masks,",
        sum(len(m["contours"]) for m in masks),
        "contours,",
        len(crops),
        "crops",
    )


if __name__ == "__main__":
    main()
