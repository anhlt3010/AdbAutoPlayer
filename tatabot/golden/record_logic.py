"""Record inputs and outputs of the bot's pure logic into ``data/logic.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_logic.py``.
Every output is produced by calling the bot's own function.
"""

import dataclasses
import json
import logging
import tomllib
from pathlib import Path
from unittest.mock import patch

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters import (
    auto_battle,
    battle_layout,
    formation_view,
    rally,
)
from adb_auto_player.games.clash_of_critters import formation as formation_module
from adb_auto_player.games.clash_of_critters.auto_battle import AutoBattleMixin
from adb_auto_player.games.clash_of_critters.deployment_plan import (
    plan_deployment,
    split_evolution_id,
)
from adb_auto_player.games.clash_of_critters.formation import (
    Formation,
    FormationUnit,
    StageId,
    is_boss_stage,
    load_formations,
    parse_stage,
)
from adb_auto_player.games.clash_of_critters.rally import (
    CardStatus,
    RallyCard,
    confirm_button_shown,
    find_card_titles,
    pick_candidate,
    spiral_moves,
    tap_is_safe,
)

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
SAMPLE_DIR = REPO / "src-tauri/src-python/tests/games/clash_of_critters/data"
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"

EN_DASH = chr(0x2013)
MINUS_SIGN = chr(0x2212)
PARSE_STAGE_INPUTS = [
    "15-50",
    "15 - 50",
    "1-1",
    "99-999",
    " 15-50 ",
    "Stage 15-50!",
    "15" + EN_DASH + "50",  # not accepted by the pattern
    "15" + MINUS_SIGN + "50",
    "1550",
    "115-50",  # three digits glued to the chapter
    "15-5O",  # letter O glued to the number
    "15-5000",
    "15-50x",
    "a15-50",
    "ch 4-2 and 5-6",
    "",
    "abc",
    "-50",
    "15-",
]


def _screenshot(name: str) -> np.ndarray:
    image = cv2.imdecode(
        np.fromfile(SAMPLE_DIR / name, dtype=np.uint8), cv2.IMREAD_COLOR
    )
    if image is None:
        raise RuntimeError(f"Cannot read {name}")
    return image


def _stage_json(stage: StageId | None) -> dict | None:
    return None if stage is None else {"chapter": stage.chapter, "number": stage.number}


def _unit(row: int, col: int, evolution_id: str, glitter: bool = False) -> dict:
    tatari_id, tier, _ = split_evolution_id(evolution_id)
    return {
        "row": row,
        "col": col,
        "tatari_id": tatari_id,
        "evolution_id": evolution_id,
        "tier": tier,
        "glitter": glitter,
        "name": f"unit-{row}{col}",
    }


def _formation_json(item: Formation) -> dict:
    return {
        "stage": _stage_json(item.stage),
        "index": item.index,
        "level": item.level,
        "units": [dataclasses.asdict(unit) for unit in item.units],
    }


def _formation_of(raw_units: list[dict], stage: StageId) -> Formation:
    units = tuple(
        FormationUnit(
            row=u["row"],
            col=u["col"],
            tatari_id=u["tatari_id"],
            evolution_id=u["evolution_id"],
            tier=u["tier"],
            glitter=u["glitter"],
            name=u["name"],
        )
        for u in raw_units
    )
    return Formation(stage, units)


class DictSource:
    """A fake formation source: story stages and dojo stages by "c-n" key."""

    def __init__(self, stages: dict[str, dict], dojo: dict[str, dict] | None = None):
        self.stages = stages
        self.dojo = dojo or {}

    def stage(self, stage: StageId) -> dict | None:
        """Return the story stage file."""
        return self.stages.get(str(stage))

    def dojo_stage(self, element: str, stage: StageId) -> dict | None:
        """Return the Võ Đường stage file."""
        return self.dojo.get(f"{element}/{stage}")


def _file(*formations: list[dict], level: int | None = None) -> dict:
    return {
        "formations": [
            {"source": f"src{i}", "level": level, "units": units}
            for i, units in enumerate(formations)
        ]
    }


_A = [_unit(1, 1, "water-3-2"), _unit(2, 2, "fire-1-1g", True)]
_B = [_unit(3, 3, "grass-7-3")]
SOURCE_FILES = {
    "15-49": _file(_A, _B, level=40),
    "15-50": _file(_A, _B),
    "15-51": {"formations": [], "shared_with": "15-49"},
    "15-52": {"formations": [], "shared_with": "15-57 " + EN_DASH + " 15-59"},
    "15-53": {"formations": [], "shared_with": "15-52"},  # loop: gives up
    "15-54": {"formations": [], "shared_with": "15-54"},  # itself
    "15-55": {"formations": []},
    "15-56": {
        "formations": [
            {"units": [dict(_A[0], row=9)]},  # outside the field: skipped
            {"units": []},  # empty: skipped
            {"units": [{"row": 1}]},  # a key missing: skipped
            {"units": _B, "level": "x"},  # level not an int -> None
        ]
    },
    "15-57": {"formations": [], "shared_with": "15-58"},
    "15-58": {"formations": [], "shared_with": "15-59"},
    "15-59": _file(_B),
}
DOJO_FILES = {
    "grass/4-1": _file(_A),
    "grass/4-2": {"formations": [], "shared_with": "4-1"},
}


def parse_stage_cases() -> list[dict]:
    """Cases of ``formation.parse_stage`` and ``is_boss_stage``."""
    cases = []
    for text in PARSE_STAGE_INPUTS:
        stage = parse_stage(text)
        cases.append(
            {
                "id": f"parse_stage/{text!r}",
                "input": text,
                "output": _stage_json(stage),
                "is_boss": None if stage is None else is_boss_stage(stage),
            }
        )
    return cases


def plan_deployment_cases() -> list[dict]:
    """Cases of ``deployment_plan.plan_deployment`` and ``split_evolution_id``."""
    stage = StageId(15, 50)
    scenarios = {
        "exact": (
            [_unit(1, 1, "water-3-2"), _unit(1, 2, "fire-1-1")],
            ["water-3-2", "fire-1-1"],
            15,
        ),
        "glitter_flag_swap": (
            [_unit(1, 1, "water-3-2", True), _unit(1, 2, "fire-1-1")],
            ["water-3-2", "fire-1-1g"],
            15,
        ),
        "nearest_tier": (
            [_unit(1, 1, "water-3-2")],
            ["water-3-1", "water-3-4"],
            15,
        ),
        "tie_prefers_higher_tier": (
            [_unit(1, 1, "water-3-3")],
            ["water-3-2", "water-3-4"],
            15,
        ),
        "tie_normal_before_glitter": (
            [_unit(1, 1, "water-3-3")],
            ["water-3-4g", "water-3-4"],
            15,
        ),
        "not_owned": (
            [_unit(1, 1, "water-3-2"), _unit(1, 2, "fire-1-1")],
            ["water-3-2"],
            15,
        ),
        "used_once": (
            [_unit(1, 1, "water-3-2"), _unit(1, 2, "water-3-2")],
            ["water-3-2"],
            15,
        ),
        "second_unit_takes_next_tier": (
            [_unit(1, 1, "water-3-2"), _unit(1, 2, "water-3-2")],
            ["water-3-2", "water-3-3"],
            15,
        ),
        "cut_to_max_units": (
            [_unit(1, c, "water-3-2") for c in range(1, 5)],
            ["water-3-2"],
            2,
        ),
        "nothing_owned": ([_unit(1, 1, "water-3-2")], [], 15),
    }
    cases = []
    for name, (units, owned, max_units) in sorted(scenarios.items()):
        with patch.object(logging, "warning"):
            placements = plan_deployment(_formation_of(units, stage), owned, max_units)
        cases.append(
            {
                "id": f"plan_deployment/{name}",
                "units": units,
                "owned": owned,
                "max_units": max_units,
                "output": [
                    {
                        "row": p.unit.row,
                        "col": p.unit.col,
                        "evolution_id": p.evolution_id,
                    }
                    for p in placements
                ],
            }
        )
    for evolution_id in ("water-3-2", "water-3-2g", "fire-12-10"):
        tatari_id, tier, glitter = split_evolution_id(evolution_id)
        cases.append(
            {
                "id": f"split_evolution_id/{evolution_id}",
                "input": evolution_id,
                "output": {"tatari_id": tatari_id, "tier": tier, "glitter": glitter},
            }
        )
    return cases


def load_formations_cases() -> list[dict]:
    """Cases of ``formation.load_formations`` and ``load_dojo_formations``."""
    source = DictSource(SOURCE_FILES, DOJO_FILES)
    cases = []
    for key in [*sorted(SOURCE_FILES), "15-99"]:
        stage = parse_stage(key)
        with patch.object(logging, "warning"):
            result = load_formations(source, stage)
        cases.append(
            {
                "id": f"load_formations/{key}",
                "stage": key,
                "files": SOURCE_FILES,
                "output": [_formation_json(item) for item in result],
            }
        )
    for key in sorted(DOJO_FILES):
        element, name = key.split("/")
        result = formation_module.load_dojo_formations(
            source, element, parse_stage(name)
        )
        cases.append(
            {
                "id": f"load_dojo_formations/{key}",
                "element": element,
                "stage": name,
                "files": DOJO_FILES,
                "output": [_formation_json(item) for item in result],
            }
        )
    return cases


class _Bot(AutoBattleMixin):
    """The mixin without a device, to call ``_plan_for``."""

    device = None
    settings = None

    def _tap_common_button(self) -> bool:
        return False


def plan_for_cases() -> list[dict]:
    """Cases of ``AutoBattleMixin._plan_for``: the steps of a stage plan."""
    source = DictSource(SOURCE_FILES)
    cases = []
    for key in ("15-49", "15-50", "15-51", "15-55", "15-99", "15-60"):
        stage = parse_stage(key)
        is_boss = is_boss_stage(stage)
        bot = object.__new__(_Bot)
        with (
            patch.object(auto_battle, "get_api", return_value=source),
            patch.object(logging, "warning"),
        ):
            bot._plan_for(stage, is_boss)
        steps = bot._plan_steps or []
        cases.append(
            {
                "id": f"plan_for/{key}",
                "stage": key,
                "is_boss": is_boss,
                "files": SOURCE_FILES,
                "steps": [
                    None
                    if step is None
                    else {"index": step.index, "units": len(step.units)}
                    for step in steps
                ],
                "pos": bot._plan_pos,
                "fights": bot._plan_fights,
            }
        )
    return cases


def rally_cases(manifest: dict) -> list[dict]:
    """Cases of the rally card finder, popup colour test and pick_candidate."""
    cases = []
    for screen in sorted(manifest["logic"]["rally_screens"]):
        image = _screenshot(screen)
        titles = sorted(find_card_titles(image))
        cases.append(
            {
                "id": f"find_card_titles/{screen}",
                "screenshot": screen,
                "count": len(titles),
                "titles": [list(title) for title in titles],
            }
        )
        cases.append(
            {
                "id": f"confirm_button_shown/{screen}",
                "screenshot": screen,
                "output": confirm_button_shown(image),
            }
        )
    open_, full, joined, waiting = (
        CardStatus.OPEN,
        CardStatus.FULL,
        CardStatus.JOINED,
        CardStatus.WAITING,
    )
    picks = {
        "empty": ([], []),
        "topmost_open": ([(200, 900, open_), (700, 300, open_)], []),
        "tie_leftmost": ([(700, 300, open_), (200, 300, waiting)], []),
        "skips_full_and_joined": (
            [(100, 200, full), (300, 250, joined), (500, 800, open_)],
            [],
        ),
        "all_full": ([(100, 200, full), (300, 250, joined)], []),
        "skip_same_card": ([(200, 300, open_), (700, 900, open_)], [(250, 340)]),
        "skip_boundary": (
            [(200, 300, open_), (700, 900, open_)],
            [
                (200 + rally.SAME_CARD_PIXELS, 300),
            ],
        ),
        "skip_just_outside": (
            [(200, 300, open_), (700, 900, open_)],
            [(200 + rally.SAME_CARD_PIXELS + 1, 300)],
        ),
    }
    for name, (cards, skip) in sorted(picks.items()):
        chosen = pick_candidate(
            [RallyCard(x, y, status) for x, y, status in cards], skip
        )
        cases.append(
            {
                "id": f"pick_candidate/{name}",
                "cards": [{"x": x, "y": y, "status": str(s)} for x, y, s in cards],
                "skip": [list(point) for point in skip],
                "output": None
                if chosen is None
                else {"x": chosen.x, "y": chosen.y, "status": str(chosen.status)},
            }
        )
    for x, y in ((540, 945), (20, 20), (540, 1850), (1070, 1000), (540, 120)):
        cases.append(
            {"id": f"tap_is_safe/{x},{y}", "x": x, "y": y, "output": tap_is_safe(x, y)}
        )
    for count in (0, 1, 5, 8):
        cases.append(
            {
                "id": f"spiral_moves/{count}",
                "count": count,
                "output": [list(move) for move in spiral_moves(count)],
            }
        )
    return cases


def _point(point) -> list[int]:
    return [point.x, point.y]


def _layout_json(layout: battle_layout.PrepLayout) -> dict:
    out = {}
    for field in dataclasses.fields(layout):
        value = getattr(layout, field.name)
        out[field.name] = _point(value) if hasattr(value, "x") else value
    return out


def layout_cases(manifest: dict) -> list[dict]:
    """Constants and pure functions of ``battle_layout``."""
    cases = [
        {
            "id": "battle_layout/constants",
            "output": {
                "BATTLE_LAYOUT": _layout_json(battle_layout.BATTLE_LAYOUT),
                "DOJO_LAYOUT": _layout_json(battle_layout.DOJO_LAYOUT),
                "STAGE_LABEL_BOX": battle_layout.STAGE_LABEL_BOX,
                "COUNTER_BOX": battle_layout.COUNTER_BOX,
                "VIEW_STAGE_BOX": None,  # filled below
                "ELEMENT_FILTER_POINTS": {
                    k: _point(v) for k, v in battle_layout.ELEMENT_FILTER_POINTS.items()
                },
                "ALL_FILTER_POINT": _point(battle_layout.ALL_FILTER_POINT),
                "CLEAR_FIELD_POINT": _point(battle_layout.CLEAR_FIELD_POINT),
                "DRAG_MAX_RATIO": battle_layout.DRAG_MAX_RATIO,
                "MAX_DEPLOYED": battle_layout.MAX_DEPLOYED,
                "CARD_SIZE": battle_layout.CARD_SIZE,
                "ELEMENT_ICON_BOX": battle_layout.ELEMENT_ICON_BOX,
                "CARD_ART_BOX": battle_layout.CARD_ART_BOX,
                "TRAY_BOX": battle_layout.TRAY_BOX,
            },
        }
    ]
    cases[0]["output"]["VIEW_STAGE_BOX"] = formation_view.VIEW_STAGE_BOX
    layouts = {
        "battle": battle_layout.BATTLE_LAYOUT,
        "dojo": battle_layout.DOJO_LAYOUT,
    }
    for name, layout in layouts.items():
        cases.append(
            {
                "id": f"cell_center/{name}",
                "layout": name,
                "output": [
                    [
                        _point(battle_layout.cell_center(r, c, layout))
                        for c in range(1, len(layout.field_columns_x) + 1)
                    ]
                    for r in range(1, len(layout.field_rows_y) + 1)
                ],
            }
        )
        cases.append(
            {
                "id": f"tray_slots/{name}",
                "layout": name,
                "output": [_point(p) for p in battle_layout.tray_slots(layout)],
                "boxes": [
                    list(battle_layout.card_box(p, layout))
                    for p in battle_layout.tray_slots(layout)
                ],
            }
        )
    drags = {
        "steep": ((1000, 1285), 1, 5, []),
        "sideways": ((110, 1285), 5, 5, []),
        "sideways_occupied": ((110, 1285), 5, 5, [(4, 5), (4, 4), (3, 5)]),
        "sideways_all_taken": (
            (110, 1285),
            5,
            5,
            [(r, c) for r in range(1, 6) for c in range(1, 6) if (r, c) != (5, 5)],
        ),
    }
    for name, (card, row, col, occupied) in sorted(drags.items()):
        path = battle_layout.plan_drag(battle_layout.Point(*card), row, col, occupied)
        cases.append(
            {
                "id": f"plan_drag/{name}",
                "card": list(card),
                "row": row,
                "col": col,
                "occupied": [list(cell) for cell in occupied],
                "output": [_point(p) for p in path],
            }
        )
    for screen in sorted(manifest["logic"]["prep_screens"]):
        image = _screenshot(screen)
        cases.append(
            {
                "id": f"find_card_lefts/{screen}",
                "screenshot": screen,
                "layout": "battle",
                "output": battle_layout.find_card_lefts(image),
            }
        )
    return cases


def record() -> dict[str, list[dict]]:
    """Return every group of cases."""
    manifest = tomllib.loads((GOLDEN / "manifest.toml").read_text(encoding="utf-8"))
    groups = {
        "parse_stage": parse_stage_cases(),
        "plan_deployment": plan_deployment_cases(),
        "load_formations": load_formations_cases(),
        "plan_for": plan_for_cases(),
        "rally": rally_cases(manifest),
        "battle_layout": layout_cases(manifest),
    }
    SCREENS.mkdir(parents=True, exist_ok=True)
    for name in sorted(
        {
            case["screenshot"]
            for cases in groups.values()
            for case in cases
            if "screenshot" in case
        }
    ):
        (SCREENS / name).write_bytes((SAMPLE_DIR / name).read_bytes())
    return groups


def main() -> None:
    """Write ``data/logic.json``."""
    groups = record()
    (DATA / "logic.json").write_text(
        json.dumps(groups, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print({name: len(cases) for name, cases in groups.items()})


if __name__ == "__main__":
    main()
