"""Record the deployment behaviour into ``data/deploy.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_deploy.py``.
The drag and drop deployment runs on a fake preparation screen (a tray of pages per
element, a deployed counter, frames that encode the tray position); every input,
sleep, capture, log line and result comes from the bot's own ``DeployMixin``. The
tray element vote, the Võ Đường labels and the counter pattern are recorded on the
golden screens.
"""

import json
import logging
import shutil
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters import deploy, formation_view
from adb_auto_player.games.clash_of_critters.battle_layout import (
    ALL_FILTER_POINT,
    BATTLE_LAYOUT,
    DOJO_LAYOUT,
    ELEMENT_FILTER_POINTS,
)
from adb_auto_player.games.clash_of_critters.deploy import DeployMixin
from adb_auto_player.games.clash_of_critters.formation import (
    Formation,
    FormationUnit,
    StageId,
    parse_stage,
)
from adb_auto_player.games.clash_of_critters.formation_deploy import (
    read_deployed_counter,
)
from adb_auto_player.models.geometry import Point

GOLDEN = Path(__file__).resolve().parent
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"
REPO = GOLDEN.parents[1]
DOJO_ASSETS = REPO / "docs" / "superpowers" / "specs" / "assets"
DOJO_SCREENS = ("dojo_prep_cleared.png", "dojo_prep_scrolled.png")
BATTLE_SCREENS = (
    "prep_screen_cleared.png",
    "prep_screen_scrolled.png",
    "prep_screen_deployed.png",
)
STAGE = StageId(15, 50)
WIDTH, HEIGHT = 1080, 1920
SPLIT_Y = 1180
TRAY_BASE = 5
TRAY_STEP = 10
GLIDE_STEP = 7
FIELD_BASE = 10
FIELD_STEP = 40
FIELD_WRAP = 200
ALL_VIEW = "all"

COUNTER_TEXTS = (
    "hai: 1 15/15",
    "hai: 0/15",
    "Đã triển khai: 12/15",
    "0/5",
    "3 / 15 x 2/15",
    "???",
    "",
)
TYPED_STAGES = (
    "15-50",
    "15\N{EN DASH}50",
    "15\N{EM DASH}50",
    " 4 \N{MINUS SIGN} 2 ",
    "4-11",
    "abc",
    "15-500",
    "",
)


def _card(x: int, y: int, evolution_id: str, teach: bool = False) -> list:
    return [x, y, evolution_id, teach]


def _scenario(name: str, units: list, tray: dict, **options: object) -> dict:
    scenario = {
        "name": name,
        "layout": "battle",
        "units": units,
        "tray": tray,
        "glide": 0,
        "tray_poll": 0.5,
        "teach_wait": 180,
        "start_count": 0,
        "stuck_clears": 0,
        "counter_readable": True,
        "fail_drags": [],
        "fail_moves": [],
        "waiting": 0,
        "teach_at": None,
    }
    scenario.update(options)
    return scenario


SCENARIOS = (
    _scenario(
        "two_elements",
        [
            ["grass-4-2", 1, 1],
            ["fire-3-2", 2, 3],
            ["grass-3-1", 3, 3],
            ["water-5-1", 4, 4],
        ],
        {
            "grass": [
                [_card(110, 1285, "grass-4-2"), _card(288, 1285, "grass-2-1")],
                [_card(466, 1285, "grass-3-1")],
            ],
            "fire": [[_card(288, 1285, "fire-3-2")]],
        },
    ),
    _scenario(
        "flaky_fill",
        [["grass-4-2", 1, 1]],
        {"grass": [[_card(110, 1285, "grass-4-2")]]},
        fail_drags=[1, 2, 3],
    ),
    _scenario(
        "never_registers",
        [["grass-4-2", 1, 1]],
        {"grass": [[_card(110, 1285, "grass-4-2")]]},
        fail_drags=list(range(1, 13)),
    ),
    _scenario(
        "field_move",
        [["grass-4-2", 2, 2], ["water-3-3", 5, 4]],
        {
            "grass": [[_card(420, 1285, "grass-4-2")]],
            "water": [[_card(109, 1285, "water-3-3")]],
        },
        fail_moves=[1],
        glide=1,
    ),
    _scenario(
        "teaching_second_pass",
        [["grass-4-2", 1, 1], ["grass-3-1", 2, 2]],
        {
            "grass": [
                [_card(110, 1285, "grass-4-2"), _card(288, 1285, "grass-3-1", True)],
            ]
        },
        waiting=1,
        teach_at=20.0,
    ),
    _scenario(
        "teaching_timeout",
        [["grass-4-2", 1, 1], ["grass-3-1", 2, 2]],
        {
            "grass": [
                [_card(110, 1285, "grass-4-2"), _card(288, 1285, "grass-3-1", True)],
            ]
        },
        waiting=2,
        teach_wait=5,
    ),
    _scenario(
        "dojo",
        [["grass-4-2", 1, 1], ["grass-3-1", 2, 3]],
        {
            ALL_VIEW: [
                [_card(132, 1354, "grass-4-2")],
                [_card(337, 1354, "grass-3-1")],
            ]
        },
        layout="dojo",
        glide=2,
        tray_poll=0.25,
    ),
    _scenario(
        "dojo_teaching",
        [["grass-4-2", 1, 1]],
        {ALL_VIEW: [[_card(132, 1354, "grass-4-2", True)]]},
        layout="dojo",
        waiting=1,
        teach_at=3.0,
    ),
    _scenario(
        "counter_unreadable",
        [["grass-4-2", 1, 1], ["grass-3-1", 2, 2]],
        {"grass": [[_card(110, 1285, "grass-4-2")]], "fire": []},
        counter_readable=False,
    ),
    _scenario(
        "clear_stuck",
        [["grass-4-2", 1, 1]],
        {"grass": [[_card(110, 1285, "grass-4-2")]]},
        start_count=3,
        stuck_clears=1,
    ),
)


class FakePreparation:
    """A preparation screen whose frames encode the tray page and field moves."""

    def __init__(self, scenario: dict) -> None:
        self.layout = DOJO_LAYOUT if scenario["layout"] == "dojo" else BATTLE_LAYOUT
        self.tray = scenario["tray"]
        self.view: str | None = None
        self.page = 0
        self.glide = 0
        self.glide_frames = scenario["glide"]
        self.count = scenario["start_count"]
        self.stuck_clears = scenario["stuck_clears"]
        self.readable = scenario["counter_readable"]
        self.fail_drags = set(scenario["fail_drags"])
        self.fail_moves = set(scenario["fail_moves"])
        self.drags = 0
        self.moves = 0
        self.field_moves = 0
        self.placed: set[str] = set()
        self.waiting = scenario["waiting"]
        self.teach_at = scenario["teach_at"]
        self.taught = False
        self.now = 0.0
        self.inputs: list[list] = []
        self.sleeps: list[float] = []
        self.captures = 0

    def pages(self) -> list:
        """The pages of the tray under the current filter."""
        return self.tray.get(self.view or ALL_VIEW, [])

    def tick(self) -> None:
        """Teach the waiting cards once the fake clock reaches teach_at."""
        if self.teach_at is not None and not self.taught and self.now >= self.teach_at:
            self.taught = True
            self.waiting = 0

    def frame(self) -> np.ndarray:
        """One capture: field and tray bands, the tray still gliding."""
        self.captures += 1
        image = np.empty((HEIGHT, WIDTH, 3), np.uint8)
        image[:SPLIT_Y] = FIELD_BASE + (FIELD_STEP * self.field_moves) % FIELD_WRAP
        image[SPLIT_Y:] = TRAY_BASE + TRAY_STEP * self.page + GLIDE_STEP * self.glide
        if self.glide:
            self.glide -= 1
        return image

    def visible(self) -> list[tuple[Point, str | None]]:
        """The cards of the visible page, after one capture."""
        self.tick()
        self.frame()
        pages = self.pages()
        if not pages:
            return []
        cards = []
        for x, y, evolution_id, teach in pages[self.page]:
            hidden = evolution_id in self.placed or (teach and not self.taught)
            cards.append((Point(x, y), None if hidden else evolution_id))
        return cards

    def read_counter(self) -> int | None:
        """The deployed counter, after one capture."""
        self.frame()
        return self.count if self.readable else None

    def waiting_count(self) -> int:
        """Crops of unrecognized cards waiting for the user."""
        self.tick()
        return self.waiting

    def sleep(self, seconds: float) -> None:
        """Advance the fake clock."""
        self.sleeps.append(seconds)
        self.now += seconds

    def tap(self, point: Point) -> None:
        """A tap: clear button or element filter."""
        self.inputs.append(["tap", point.x, point.y])
        xy = (point.x, point.y)
        clear = self.layout.clear_field_point
        if xy == (clear.x, clear.y):
            if self.stuck_clears:
                self.stuck_clears -= 1
            else:
                self.count = 0
                self.placed.clear()
            return
        views = {(p.x, p.y): e for e, p in ELEMENT_FILTER_POINTS.items()}
        views[(ALL_FILTER_POINT.x, ALL_FILTER_POINT.y)] = None
        if xy in views:
            self.view = views[xy]
            self.page = 0
            self.glide = self.glide_frames

    def swipe(self, start: Point, end: Point, duration: float) -> None:
        """A swipe: tray scroll, card drag or field move."""
        self.inputs.append(["swipe", start.x, start.y, end.x, end.y, duration])
        scroll_y = self.layout.scroll_y
        if start.y == scroll_y and end.y == scroll_y:
            step = 1 if start.x > end.x else -1
            page = min(max(self.page + step, 0), max(len(self.pages()) - 1, 0))
            if page != self.page:
                self.page = page
                self.glide = self.glide_frames
            return
        if start.y >= SPLIT_Y > end.y:
            self.drags += 1
            if self.drags in self.fail_drags:
                return
            self.count += 1
            pages = self.pages()
            for x, y, evolution_id, _ in pages[self.page] if pages else []:
                if (x, y) == (start.x, start.y):
                    self.placed.add(evolution_id)
            return
        if start.y < SPLIT_Y and end.y < SPLIT_Y:
            self.moves += 1
            if self.moves not in self.fail_moves:
                self.field_moves += 1


class _RecordingBot(DeployMixin):
    device = None
    settings = None


class _Records(logging.Handler):
    def __init__(self) -> None:
        super().__init__(logging.INFO)
        self.lines: list[list[str]] = []
        self.events: list[str] = []

    def emit(self, record: logging.LogRecord) -> None:
        self.lines.append([record.levelname, record.getMessage()])
        if getattr(record, "open_card_teaching", False):
            self.events.append(record.viewer_mode)


def _unit(evolution_id: str, row: int, col: int) -> FormationUnit:
    tatari_id, tier = evolution_id.rsplit("-", 1)
    return FormationUnit(row, col, tatari_id, evolution_id, int(tier), False)


def _bot(game: FakePreparation, scenario: dict) -> _RecordingBot:
    bot = object.__new__(_RecordingBot)
    bot.settings = SimpleNamespace(
        auto_battle=SimpleNamespace(
            tray_settle_poll_seconds=scenario["tray_poll"],
            card_teaching_wait_seconds=scenario["teach_wait"],
        )
    )
    bot._layout = game.layout
    bot.tap = lambda point, log=True: game.tap(point)
    bot.device = SimpleNamespace(
        swipe=lambda start, end, duration: game.swipe(start, end, duration)
    )
    bot.get_screenshot = game.frame
    bot._apply_vertical_offset = lambda point: point
    bot._visible_cards = game.visible
    bot._read_deployed_count = game.read_counter
    bot._get_recognizer = lambda: SimpleNamespace(waiting_count=game.waiting_count)
    return bot


def sequence_case(scenario: dict) -> dict:
    """Run ``_deploy_formation_by_drag`` on the fake screen of a scenario."""
    game = FakePreparation(scenario)
    bot = _bot(game, scenario)
    units = tuple(_unit(*unit) for unit in scenario["units"])
    records = _Records()
    root = logging.getLogger()
    level = root.level
    root.addHandler(records)
    root.setLevel(logging.INFO)
    try:
        with (
            patch.object(deploy, "sleep", game.sleep),
            patch.object(deploy, "monotonic", lambda: game.now),
        ):
            result = bot._deploy_formation_by_drag(Formation(STAGE, units))
    finally:
        root.removeHandler(records)
        root.setLevel(level)
    return {
        **scenario,
        "inputs": game.inputs,
        "sleeps": game.sleeps,
        "captures": game.captures,
        "result": {
            "count": result.count,
            "needed": result.needed,
            "blocked": result.blocked,
        },
        "logs": records.lines,
        "events": records.events,
    }


def _read(name: str) -> np.ndarray:
    image = cv2.imread(str(SCREENS / name))
    if image is None:
        raise FileNotFoundError(name)
    return image


def _copy_dojo_screens() -> None:
    for name in DOJO_SCREENS:
        shutil.copyfile(DOJO_ASSETS / name, SCREENS / name)


def _vote(screenshot: np.ndarray, layout_name: str, scripted: list | None) -> dict:
    layout = DOJO_LAYOUT if layout_name == "dojo" else BATTLE_LAYOUT
    real = formation_view.classify_element
    votes: list[str | None] = []
    answers = iter(scripted or [])

    def classify(icon: np.ndarray) -> str | None:
        element = next(answers, None) if scripted is not None else real(icon)
        votes.append(element)
        return element

    with patch.object(formation_view, "classify_element", classify):
        element = formation_view.read_tray_element(screenshot, layout)
    return {"votes": votes, "element": element}


def tray_element_cases() -> list[dict]:
    """``read_tray_element`` on golden screens, real and scripted votes."""
    cases = []
    for name in DOJO_SCREENS:
        cases.append(
            {"screen": name, "layout": "dojo", "scripted": None}
            | _vote(_read(name), "dojo", None)
        )
    for name in BATTLE_SCREENS:
        cases.append(
            {"screen": name, "layout": "battle", "scripted": None}
            | _vote(_read(name), "battle", None)
        )
    scripted = (
        ["grass"],
        ["grass", "grass"],
        ["grass", "grass", "fire", "fire"],
        ["grass", "grass", "fire", "fire", "fire"],
        [None, "water", None, "water", "rock"],
        ["lightning", "rock", "fire", "water", "grass"],
        [],
    )
    for votes in scripted:
        cases.append(
            {"screen": DOJO_SCREENS[0], "layout": "dojo", "scripted": list(votes)}
            | _vote(_read(DOJO_SCREENS[0]), "dojo", list(votes))
        )
    return cases


def dojo_label_cases() -> list[dict]:
    """The stage label and the counter of the Võ Đường screens."""
    cases = []
    for name in DOJO_SCREENS:
        screenshot = _read(name)
        left, top, right, bottom = DOJO_LAYOUT.stage_label_box
        text = formation_view._ocr().extract_text(screenshot[top:bottom, left:right])
        stage = formation_view.read_stage_from_screenshot(
            screenshot, DOJO_LAYOUT.stage_label_box
        )
        cases.append(
            {
                "screen": name,
                "stage_text": text,
                "stage": str(stage) if stage else None,
                "counter": read_deployed_counter(screenshot, DOJO_LAYOUT),
            }
        )
    for name in BATTLE_SCREENS:
        cases.append(
            {
                "screen": name,
                "stage_text": None,
                "stage": None,
                "counter": read_deployed_counter(_read(name), BATTLE_LAYOUT),
            }
        )
    return cases


def counter_cases() -> list[dict]:
    """The counter pattern on OCR texts."""
    cases = []
    for text in COUNTER_TEXTS:
        match = deploy._COUNTER_PATTERN.search(text)
        cases.append({"text": text, "value": int(match.group(1)) if match else None})
    return cases


def typed_stage_cases() -> list[dict]:
    """A stage typed in the viewer, dashes normalised first."""
    cases = []
    for text in TYPED_STAGES:
        typed = parse_stage(text.translate(formation_view._DASHES))
        raw = parse_stage(text)
        cases.append(
            {
                "text": text,
                "typed": str(typed) if typed else None,
                "raw": str(raw) if raw else None,
            }
        )
    return cases


def main() -> None:
    """Write ``data/deploy.json``."""
    _copy_dojo_screens()
    out = {
        "constants": {
            "split_y": SPLIT_Y,
            "tray_base": TRAY_BASE,
            "tray_step": TRAY_STEP,
            "glide_step": GLIDE_STEP,
            "field_base": FIELD_BASE,
            "field_step": FIELD_STEP,
            "field_wrap": FIELD_WRAP,
        },
        "sequences": [sequence_case(s) for s in SCENARIOS],
        "tray_element": tray_element_cases(),
        "dojo_labels": dojo_label_cases(),
        "counter": counter_cases(),
        "typed_stage": typed_stage_cases(),
    }
    (DATA / "deploy.json").write_text(
        json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print({k: len(v) for k, v in out.items() if isinstance(v, list)})


if __name__ == "__main__":
    main()
