"""Record OCR crops of the Python bot and what its OCR reads into ``data/ocr.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_ocr.py``.
The crop boxes are the bot's own constants (``battle_layout``, ``formation_view``);
the text is ``RapidOCRBackend().extract_text`` of the crop, exactly like production.
"""

import json
import tomllib
from pathlib import Path

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters import formation_view
from adb_auto_player.games.clash_of_critters.battle_layout import BATTLE_LAYOUT
from adb_auto_player.games.clash_of_critters.deploy import _COUNTER_PATTERN
from adb_auto_player.games.clash_of_critters.formation import parse_stage
from adb_auto_player.ocr import RapidOCRBackend

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
SAMPLE_DIR = REPO / "src-tauri/src-python/tests/games/clash_of_critters/data"
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"
CROPS = DATA / "crops"

# kind -> (manifest key, box taken from the bot, how the bot parses the text)
KINDS = {
    "stage_label": ("stage_label_screens", BATTLE_LAYOUT.stage_label_box),
    "view_stage": ("view_stage_screens", formation_view.VIEW_STAGE_BOX),
    "counter": ("counter_screens", BATTLE_LAYOUT.counter_box),
}


def _parsed(kind: str, text: str) -> dict | None:
    if kind == "counter":
        match = _COUNTER_PATTERN.search(text)
        return {"deployed": int(match.group(1))} if match else None
    stage = parse_stage(text)
    return {"chapter": stage.chapter, "number": stage.number} if stage else None


def record() -> list[dict]:
    """Crop every region of the manifest, OCR it and return the cases."""
    manifest = tomllib.loads((GOLDEN / "manifest.toml").read_text(encoding="utf-8"))
    ocr = RapidOCRBackend()
    CROPS.mkdir(parents=True, exist_ok=True)
    SCREENS.mkdir(parents=True, exist_ok=True)
    cases: list[dict] = []
    for kind, (key, box) in sorted(KINDS.items()):
        left, top, right, bottom = box
        for screen in sorted(manifest["ocr"][key]):
            image = cv2.imdecode(
                np.fromfile(SAMPLE_DIR / screen, dtype=np.uint8), cv2.IMREAD_COLOR
            )
            # The viewer scales any screenshot to 1080x1920 first.
            if kind == "view_stage":
                image = formation_view._scaled(image)
            crop = image[top:bottom, left:right]
            name = f"{kind}__{Path(screen).stem}.png"
            ok, encoded = cv2.imencode(".png", crop)
            if not ok:
                raise RuntimeError(f"Cannot encode {name}")
            (CROPS / name).write_bytes(encoded.tobytes())
            (SCREENS / screen).write_bytes((SAMPLE_DIR / screen).read_bytes())
            text = ocr.extract_text(crop)
            cases.append(
                {
                    "id": f"{kind}/{screen}",
                    "kind": kind,
                    "screenshot": screen,
                    "box": [left, top, right, bottom],
                    "crop_png": f"crops/{name}",
                    "text": text,
                    "parsed": _parsed(kind, text),
                }
            )
    cases.sort(key=lambda case: case["id"])
    return cases


def main() -> None:
    """Write ``data/ocr.json``."""
    cases = record()
    (DATA / "ocr.json").write_text(
        json.dumps(cases, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print(f"{len(cases)} OCR cases")


if __name__ == "__main__":
    main()
