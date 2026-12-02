"""Record the card recognizer of the Python bot into ``data/cards.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_cards.py``
(add ``--refresh`` to download the tatari database again).

The tatari database comes from the public API through the bot's own client
(``TatariApi``, read-only GETs). Only the tatari of ``SPRITE_ELEMENTS`` are kept,
with their sprites, in ``data/api/tatari_db/``; every recorded result is computed
on that reduced database, so the Rust tests run offline on the same data. Cards of
other elements have no candidate sprite and are recorded as unrecognized.
"""

import json
import shutil
import sys
import tempfile
import tomllib
from pathlib import Path

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters.battle_layout import (
    ELEMENT_ICON_BOX,
    card_box,
    tray_slots,
)
from adb_auto_player.games.clash_of_critters.card_recognition import (
    CardRecognizer,
    _Candidate,
    CardTemplateStore,
    art_match_score,
    classify_element,
    is_deployed,
)
from adb_auto_player.games.clash_of_critters.tatari_api import TatariApi
from adb_auto_player.games.clash_of_critters.tatari_db import Sprite, TatariDb

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
SAMPLE_DIR = REPO / "src-tauri/src-python/tests/games/clash_of_critters/data"
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"
CARDS = DATA / "cards"
DB_DIR = DATA / "api" / "tatari_db"
DB_FILE = "tatari_db.json"
SCORE_DIGITS = 6
YELLOW = (0, 255, 255)


def _manifest() -> dict:
    return tomllib.loads((GOLDEN / "manifest.toml").read_text(encoding="utf-8"))[
        "cards"
    ]


def fetch_db(elements: list[str]) -> None:
    """Download the database and keep the tatari of ``elements`` with sprites."""
    with tempfile.TemporaryDirectory() as tmp:
        api = TatariApi(Path(tmp))
        api.db()
        root = api.db_root
        data = json.loads((root / DB_FILE).read_text(encoding="utf-8"))
        data["tataris"] = [
            t for t in data["tataris"] if str(t["type"]).lower() in elements
        ]
        if DB_DIR.exists():
            shutil.rmtree(DB_DIR)
        (DB_DIR / "images").mkdir(parents=True)
        for tatari in data["tataris"]:
            for evolution in tatari["evolutions"]:
                for key in ("normal", "glitter"):
                    entry = evolution.get(key)
                    if entry:
                        shutil.copy(root / entry["image"], DB_DIR / entry["image"])
        (DB_DIR / DB_FILE).write_text(
            json.dumps(data, indent=1, ensure_ascii=False) + "\n", encoding="utf-8"
        )


def _read(path: Path) -> np.ndarray:
    image = cv2.imdecode(np.fromfile(path, dtype=np.uint8), cv2.IMREAD_COLOR)
    if image is None:
        raise RuntimeError(f"Cannot read {path}")
    return image


def collect_cards(manifest: dict) -> dict[str, tuple[dict, np.ndarray]]:
    """Every recorded card by id: its source description and its pixels."""
    cards: dict[str, tuple[dict, np.ndarray]] = {}
    CARDS.mkdir(parents=True, exist_ok=True)
    for name in manifest["files"]:
        shutil.copy(SAMPLE_DIR / name, CARDS / name)
        cards[f"file/{name}"] = ({"file": f"cards/{name}"}, _read(CARDS / name))
    for screen in manifest["screens"]:
        shutil.copy(SAMPLE_DIR / screen, SCREENS / screen)
        image = _read(SCREENS / screen)
        for index, slot in enumerate(tray_slots()):
            box = list(card_box(slot))
            left, top, right, bottom = box
            source = {"screenshot": screen, "box": box}
            cards[f"{screen}#{index}"] = (source, image[top:bottom, left:right].copy())
    source, card = cards[manifest["painted_card"]]
    painted = card.copy()
    left, top, right, bottom = ELEMENT_ICON_BOX
    painted[top:bottom, left:right] = YELLOW
    cards["painted_icon"] = ({**source, "paint_icon": list(YELLOW)}, painted)
    return cards


class _Recorder(CardRecognizer):
    """The bot's recognizer, keeping the scores of every sprite it compares."""

    def __init__(self, db: TatariDb, templates: CardTemplateStore) -> None:
        super().__init__(db, templates)
        self.scored: list[dict] = []

    def _score(
        self, sprite: Sprite, template: np.ndarray, region_colour: np.ndarray
    ) -> _Candidate:
        candidate = super()._score(sprite, template, region_colour)
        self.scored.append(
            {
                "evolution_id": sprite.evolution_id,
                "outline": round(candidate.outline, SCORE_DIGITS),
                "colour": round(candidate.colour, SCORE_DIGITS),
            }
        )
        return candidate


def recognition_cases(
    db: TatariDb, cards: dict[str, tuple[dict, np.ndarray]], told: dict[str, str]
) -> list[dict]:
    """``CardRecognizer.recognize`` on each card with an empty template store."""
    cases = []
    runs = [(card_id, None) for card_id in cards]
    runs += [(card_id, element) for card_id, element in told.items()]
    left, top, right, bottom = ELEMENT_ICON_BOX
    for card_id, element in runs:
        card = cards[card_id][1]
        with tempfile.TemporaryDirectory() as tmp:
            recognizer = _Recorder(db, CardTemplateStore(Path(tmp)))
            result = recognizer.recognize(card, element=element)
            saved = sorted(p.name for p in Path(tmp).rglob("*.png"))
        cases.append(
            {
                "id": f"{card_id}|{element}",
                "card": card_id,
                "element_arg": element,
                "icon_element": classify_element(card[top:bottom, left:right]),
                "deployed": is_deployed(card),
                "result": result,
                "saved_templates": saved,
                "candidates": recognizer.scored,
            }
        )
        print(card_id, element, result, len(recognizer.scored))
    return cases


def art_match_cases(
    cards: dict[str, tuple[dict, np.ndarray]], pairs: list[list[str]]
) -> list[dict]:
    """``art_match_score`` of card pairs (the 0.8 same-card test)."""
    return [
        {
            "id": f"{a}~{b}",
            "card": a,
            "other": b,
            "score": round(art_match_score(cards[a][1], cards[b][1]), SCORE_DIGITS),
        }
        for a, b in pairs
    ]


def unrecognized_name_cases(
    db: TatariDb, cards: dict[str, tuple[dict, np.ndarray]], names: list[str]
) -> list[dict]:
    """File names ``CardRecognizer._save_unrecognized`` gives a crop."""
    cases = []
    for card_id in names:
        for element in (None, "fire"):
            with tempfile.TemporaryDirectory() as tmp:
                folder = Path(tmp) / "unrecognized"
                recognizer = CardRecognizer(
                    db, CardTemplateStore(Path(tmp) / "cards"), debug_dir=folder
                )
                recognizer._save_unrecognized(cards[card_id][1], element)
                (saved,) = [p.name for p in folder.glob("*.png")]
            cases.append(
                {
                    "id": f"{card_id}|{element}",
                    "card": card_id,
                    "element_arg": element,
                    "name": saved,
                }
            )
    return cases


def store_cases(
    cards: dict[str, tuple[dict, np.ndarray]], scenarios: list[dict]
) -> list[dict]:
    """``CardTemplateStore.match`` after saving some cards as templates."""
    cases = []
    for scenario in scenarios:
        with tempfile.TemporaryDirectory() as tmp:
            store = CardTemplateStore(Path(tmp))
            for evolution_id, card_id in scenario["saved"]:
                store.save(evolution_id, cards[card_id][1])
            result = store.match(cards[scenario["query"]][1], scenario["element"])
        cases.append({**scenario, "result": result})
    return cases


def main() -> None:
    """Write ``data/cards.json``."""
    manifest = _manifest()
    if "--refresh" in sys.argv or not (DB_DIR / DB_FILE).is_file():
        fetch_db(manifest["sprite_elements"])
    db = TatariDb.load(DB_DIR)
    cards = collect_cards(manifest)
    out = {
        "db": "api/tatari_db",
        "sprite_elements": manifest["sprite_elements"],
        "cards": {card_id: source for card_id, (source, _) in cards.items()},
        "recognition": recognition_cases(db, cards, manifest["told_elements"]),
        "art_match": art_match_cases(cards, manifest["art_pairs"]),
        "unrecognized_names": unrecognized_name_cases(
            db, cards, manifest["unrecognized_names"]
        ),
        "store": store_cases(cards, manifest["store"]),
    }
    (DATA / "cards.json").write_text(
        json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print({k: len(v) for k, v in out.items() if isinstance(v, list)})


if __name__ == "__main__":
    main()
