"""Record template-match results of the Python bot into ``data/templates.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_templates.py``.
Every number comes from ``TemplateMatcher`` of the bot, the thresholds from the
bot's own constants.
"""

import inspect
import json
import shutil
import tomllib
from pathlib import Path

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters import rally
from adb_auto_player.image_manipulation import IO
from adb_auto_player.models import ConfidenceValue
from adb_auto_player.models.template_matching import MatchMode
from adb_auto_player.template_matching import TemplateMatcher

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
BOT_DIR = REPO / "src-tauri/src-python/adb_auto_player/games/clash_of_critters"
TEMPLATE_DIR = BOT_DIR / "templates"
SAMPLE_DIR = REPO / "src-tauri/src-python/tests/games/clash_of_critters/data"
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"

# The default of the matcher (and of ``Game.default_threshold``).
DEFAULT_THRESHOLD: ConfidenceValue = (
    inspect.signature(TemplateMatcher.find_template_match)
    .parameters["threshold"]
    .default
)
# Templates the bot searches with another threshold.
THRESHOLD_OF = {rally.RALLY_CONFIRM_BUTTON: rally.RALLY_CONFIRM_THRESHOLD}
# find_all_template_matches is what the bot uses for these.
FIND_ALL = {rally.RALLY_LIST_JOIN_BUTTON}


def _case(
    mode: str,
    screen: str,
    template: str,
    kind: str,
    match_mode: str,
    grayscale: bool,
) -> dict:
    return {
        "id": f"{mode}/{screen}/{template}/{match_mode}/gray={int(grayscale)}",
        "mode": mode,
        "screenshot": screen,
        "template": template,
        "kind": kind,
        "match_mode": match_mode,
        "grayscale": grayscale,
        "threshold": THRESHOLD_OF.get(template, DEFAULT_THRESHOLD).value,
    }


def _run_best(base, tpl_name: str, case: dict) -> None:
    threshold = THRESHOLD_OF.get(tpl_name, DEFAULT_THRESHOLD)
    gray = case["grayscale"]
    tpl = IO.load_image(TEMPLATE_DIR / tpl_name, grayscale=gray)
    mode = MatchMode(case["match_mode"])
    hit = TemplateMatcher.find_template_match(
        base, tpl, match_mode=mode, threshold=threshold, grayscale=gray
    )
    case["found"] = hit is not None
    case["x"] = hit.x if hit else None
    case["y"] = hit.y if hit else None
    case["confidence"] = float(hit.confidence.value) if hit else None
    # Best score below the threshold, to compare misses too (None if negative).
    floor = TemplateMatcher.find_template_match(
        base,
        tpl,
        match_mode=MatchMode.BEST,
        threshold=ConfidenceValue(0),
        grayscale=gray,
    )
    case["best_confidence"] = float(floor.confidence.value) if floor else None


def _run_all(base, tpl_name: str, case: dict) -> None:
    threshold = THRESHOLD_OF.get(tpl_name, DEFAULT_THRESHOLD)
    gray = case["grayscale"]
    tpl = IO.load_image(TEMPLATE_DIR / tpl_name, grayscale=gray)
    hits = TemplateMatcher.find_all_template_matches(
        base, tpl, threshold=threshold, grayscale=gray
    )
    case["found"] = bool(hits)
    case["x"] = hits[0].x if hits else None
    case["y"] = hits[0].y if hits else None
    case["confidence"] = float(hits[0].confidence.value) if hits else None
    case["best_confidence"] = case["confidence"]
    case["matches"] = [
        {"x": h.x, "y": h.y, "confidence": float(h.confidence.value)} for h in hits
    ]


def record() -> list[dict]:
    """Run every case of the manifest and return them in a stable order."""
    manifest = tomllib.loads((GOLDEN / "manifest.toml").read_text(encoding="utf-8"))
    SCREENS.mkdir(parents=True, exist_ok=True)
    cases: list[dict] = []
    used: set[str] = set()
    for mode, spec in sorted(manifest["modes"].items()):
        for screen in sorted(spec["screens"]):
            base = cv2.imdecode(
                np.fromfile(SAMPLE_DIR / screen, dtype=np.uint8),
                cv2.IMREAD_COLOR,
            )
            used.add(screen)
            for tpl_name in sorted(spec["templates"]):
                best = _case(mode, screen, tpl_name, "best", "best", False)
                _run_best(base, tpl_name, best)
                cases.append(best)
                gray = _case(mode, screen, tpl_name, "best", "best", True)
                _run_best(base, tpl_name, gray)
                cases.append(gray)
                if best["found"]:
                    top_left = _case(mode, screen, tpl_name, "best", "top_left", False)
                    _run_best(base, tpl_name, top_left)
                    cases.append(top_left)
                if tpl_name in FIND_ALL:
                    everything = _case(mode, screen, tpl_name, "all", "all", False)
                    _run_all(base, tpl_name, everything)
                    cases.append(everything)
    for screen in sorted(used):
        shutil.copyfile(SAMPLE_DIR / screen, SCREENS / screen)
    cases.sort(key=lambda case: case["id"])
    return cases


def main() -> None:
    """Write ``data/templates.json``."""
    cases = record()
    DATA.mkdir(parents=True, exist_ok=True)
    (DATA / "templates.json").write_text(
        json.dumps(cases, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print(f"{len(cases)} template cases")


if __name__ == "__main__":
    main()
