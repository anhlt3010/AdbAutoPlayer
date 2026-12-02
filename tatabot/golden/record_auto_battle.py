"""Record the auto battle behaviour into ``data/auto_battle.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_auto_battle.py``.
The bot's own ``AutoBattleMixin._run_auto_battle`` plays scripted screens; only the
input and output are replaced: the templates on screen, the stage and counter reads,
the deploy call, taps, sleeps and the clock. Every call, sleep and log line is
recorded. A second set of runs uses the golden screens with the bot's real template
matching and OCR, and the template lookups of the loop are recorded per screen.
"""

import json
import logging
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import cv2
import numpy as np
from adb_auto_player.games.clash_of_critters import auto_battle
from adb_auto_player.games.clash_of_critters.auto_battle import (
    _SCREENS,
    AUTO_FIGHT_BUTTON,
    BATTLE_REPORT_RETRY_BUTTON,
    BATTLE_REPORT_TITLE,
    CONTINUE_BUTTON,
    DEFEAT_TITLE,
    FIGHT_BUTTON,
    HUB_BATTLE_BUTTON,
    PINBALL_REWARD_CLOSE,
    PINBALL_REWARD_CONFIRM,
    PINBALL_REWARD_GEM,
    PINBALL_REWARD_UNLOCKED,
    PINBALL_REWARD_UNLOCKED_TITLE,
    PREP_REPORT_ICON,
    QUICK_DEPLOY_BUTTON,
    RETRY_BUTTON,
    STAGE_MAP_MARKER,
    VICTORY_TITLE,
    AutoBattleMixin,
)
from adb_auto_player.games.clash_of_critters.deploy import DeployResult
from adb_auto_player.games.clash_of_critters.formation import (
    Formation,
    FormationUnit,
    StageId,
    parse_stage,
)
from adb_auto_player.games.clash_of_critters.main import (
    _COMMON_BUTTONS,
    ClashOfCritters,
)
from adb_auto_player.games.clash_of_critters.settings import Settings
from adb_auto_player.models import ConfidenceValue

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"
TEMPLATE_DIR = REPO / "src-tauri/src-python/adb_auto_player/games/clash_of_critters"
TEMPLATE_DIR = TEMPLATE_DIR / "templates"
MAX_POLLS = 400
DEFAULT_DEPLOY = {"count": 15, "needed": 15, "blocked": False}
OK_BUTTON, OPEN_ALL_BUTTON, MORE_GROUP_BUTTON = _COMMON_BUTTONS

POINTS = {
    HUB_BATTLE_BUTTON: [110, 1815],
    STAGE_MAP_MARKER: [955, 1495],
    QUICK_DEPLOY_BUTTON: [392, 1805],
    FIGHT_BUTTON: [846, 1810],
    AUTO_FIGHT_BUTTON: [855, 1805],
    PREP_REPORT_ICON: [105, 987],
    DEFEAT_TITLE: [545, 457],
    RETRY_BUTTON: [395, 1665],
    VICTORY_TITLE: [540, 567],
    CONTINUE_BUTTON: [847, 1787],
    PINBALL_REWARD_GEM: [300, 700],
    PINBALL_REWARD_CLOSE: [540, 1845],
    PINBALL_REWARD_UNLOCKED: [320, 900],
    PINBALL_REWARD_UNLOCKED_TITLE: [540, 700],
    PINBALL_REWARD_CONFIRM: [540, 1500],
    BATTLE_REPORT_TITLE: [540, 200],
    BATTLE_REPORT_RETRY_BUTTON: [700, 1700],
    OPEN_ALL_BUTTON: [796, 1712],
    OK_BUTTON: [543, 1770],
    MORE_GROUP_BUTTON: [542, 1712],
}

SETTINGS = {
    "poll_interval_seconds": 2,
    "startup_wait_seconds": 7,
    "idle_limit_seconds": 10,
    "max_formation_attempts": 2,
    "keep_formation_after_win": False,
}

LOOKUPS = [
    list(_SCREENS),
    [RETRY_BUTTON],
    [CONTINUE_BUTTON],
    [FIGHT_BUTTON, AUTO_FIGHT_BUTTON],
    [PREP_REPORT_ICON],
    [BATTLE_REPORT_RETRY_BUTTON],
    [PINBALL_REWARD_UNLOCKED_TITLE],
    [PINBALL_REWARD_CONFIRM],
    [PINBALL_REWARD_GEM],
    [PINBALL_REWARD_UNLOCKED],
    [PINBALL_REWARD_CLOSE],
    list(_COMMON_BUTTONS),
]
LOOKUP_SCREENS = (
    "battle_screen.png",
    "camp_screen.png",
    "defeat_screen.png",
    "map_after_victory.png",
    "prep_screen_auto_fight.png",
    "prep_screen_cleared.png",
    "prep_screen_deployed.png",
    "prep_screen_report.png",
    "prep_screen_scrolled.png",
    "stage_map_screen.png",
    "victory_screen.png",
)


def _poll(
    *templates: str,
    stage: str | None = None,
    counter: int | None = 15,
    running: bool = True,
) -> dict:
    return {
        "templates": list(templates),
        "stage": stage,
        "counter": counter,
        "running": running,
    }


def _prep(stage: str | None, lost: bool = False, counter: int | None = 15) -> dict:
    shown = [QUICK_DEPLOY_BUTTON, FIGHT_BUTTON]
    if lost:
        shown.append(PREP_REPORT_ICON)
    return _poll(*shown, stage=stage, counter=counter)


def _fight() -> dict:
    return _poll()


def _defeat() -> dict:
    return _poll(DEFEAT_TITLE, RETRY_BUTTON, PINBALL_REWARD_CLOSE)


def _victory() -> dict:
    return _poll(VICTORY_TITLE, CONTINUE_BUTTON)


def _lost_visit(stage: str | None, counter: int | None = 15) -> list[dict]:
    return [_prep(stage, True, counter), _fight(), _defeat()]


def _scenario(name: str, polls: list[dict], **options: object) -> dict:
    settings = dict(SETTINGS)
    settings.update(options.pop("settings", {}))
    scenario = {
        "name": name,
        "settings": settings,
        "formations": {},
        "deploy_results": [],
        "polls": polls,
    }
    scenario.update(options)
    return scenario


SCENARIOS = (
    _scenario(
        "normal_stage_win_then_next_stage",
        [
            _poll(HUB_BATTLE_BUTTON),
            _poll(STAGE_MAP_MARKER),
            _prep("15-49"),
            _prep("15-49"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER, PINBALL_REWARD_CLOSE),
            _poll(QUICK_DEPLOY_BUTTON, AUTO_FIGHT_BUTTON, stage="15-51"),
            _poll(QUICK_DEPLOY_BUTTON, AUTO_FIGHT_BUTTON, stage="15-51"),
            _fight(),
            _poll(VICTORY_TITLE),
        ],
        formations={"15-49": 1, "15-51": 1},
    ),
    _scenario(
        "retry_does_not_deploy_again",
        [
            _prep("15-50"),
            _fight(),
            _defeat(),
            *_lost_visit("15-50"),
            _prep("15-50", True),
        ],
        formations={"15-50": 1},
    ),
    _scenario(
        "plan_advances_after_max_attempts",
        [
            _prep("15-49"),
            _fight(),
            _defeat(),
            *_lost_visit("15-49"),
            *_lost_visit("15-49"),
            *_lost_visit("15-49"),
            *_lost_visit("15-49"),
            *_lost_visit("15-49"),
            _prep("15-49", True),
        ],
        formations={"15-49": 2},
    ),
    _scenario(
        "empty_field_deploys_again",
        [
            _prep("15-50"),
            _fight(),
            _defeat(),
            *_lost_visit("15-50", counter=0),
            *_lost_visit("15-50", counter=None),
            _prep("15-50", True),
        ],
        formations={"15-50": 1},
        settings={"max_formation_attempts": 3},
    ),
    _scenario(
        "win_clears_plan",
        [
            _prep("15-50"),
            _fight(),
            _defeat(),
            *_lost_visit("15-50"),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-50"),
            _fight(),
            _poll(DEFEAT_TITLE),
        ],
        formations={"15-50": 2},
    ),
    _scenario(
        "unreadable_stage_stops_after_lost_visits",
        [
            _prep("15-50"),
            _fight(),
            _defeat(),
            _prep(None),
            _fight(),
            _defeat(),
            *_lost_visit(None),
            *_lost_visit("15-50"),
            *_lost_visit(None),
            *_lost_visit(None),
            *_lost_visit(None),
            *_lost_visit(None),
        ],
        formations={"15-50": 1},
        settings={"max_formation_attempts": 3},
    ),
    _scenario(
        "keep_formation_after_win",
        [
            _prep("15-50"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-51"),
            _prep("15-51"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-52"),
            _fight(),
            _defeat(),
            _prep("15-52", True),
            _prep("15-52", True),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-53", counter=0),
            _fight(),
            _poll(DEFEAT_TITLE),
        ],
        formations={"15-50": 1, "15-51": 1, "15-52": 1, "15-53": 1},
        settings={"keep_formation_after_win": True},
    ),
    _scenario(
        "keep_formation_until_a_boss",
        [
            _prep("15-50"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-51"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-60"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-61"),
            _fight(),
            _poll(VICTORY_TITLE),
        ],
        formations={"15-50": 1, "15-51": 1, "15-60": 2, "15-61": 1},
        settings={"keep_formation_after_win": True},
    ),
    _scenario(
        "keep_formation_off_by_default",
        [
            _prep("15-50"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-51"),
            _fight(),
            _poll(VICTORY_TITLE),
        ],
        formations={"15-50": 1, "15-51": 1},
    ),
    _scenario(
        "pinball_reward_screen",
        [
            _poll(PINBALL_REWARD_GEM, PINBALL_REWARD_UNLOCKED, PINBALL_REWARD_CLOSE),
            _poll(PINBALL_REWARD_UNLOCKED_TITLE, PINBALL_REWARD_CONFIRM),
            _poll(PINBALL_REWARD_GEM, PINBALL_REWARD_CLOSE),
            _poll(PINBALL_REWARD_CONFIRM),
            _poll(PINBALL_REWARD_UNLOCKED),
            _poll(PINBALL_REWARD_GEM),
            _poll(PINBALL_REWARD_CLOSE, DEFEAT_TITLE, RETRY_BUTTON),
            _poll(PINBALL_REWARD_CLOSE, STAGE_MAP_MARKER),
            _poll(PINBALL_REWARD_CLOSE),
        ],
    ),
    _scenario(
        "idle_limit_stops_loop",
        [_poll(HUB_BATTLE_BUTTON), _poll()],
    ),
    _scenario(
        "same_screen_stops_loop",
        [_poll(STAGE_MAP_MARKER)],
        settings={"idle_limit_seconds": 9, "poll_interval_seconds": 2},
    ),
    _scenario(
        "fight_button_never_found",
        [_poll(QUICK_DEPLOY_BUTTON, stage="15-49")],
        formations={"15-49": 1},
    ),
    _scenario(
        "game_restart_and_common_buttons",
        [
            _poll(HUB_BATTLE_BUTTON, running=False),
            _poll(OK_BUTTON, HUB_BATTLE_BUTTON),
            _poll(MORE_GROUP_BUTTON, OPEN_ALL_BUTTON),
            _poll(
                BATTLE_REPORT_TITLE, BATTLE_REPORT_RETRY_BUTTON, PINBALL_REWARD_CLOSE
            ),
            _poll(BATTLE_REPORT_TITLE),
            _poll(HUB_BATTLE_BUTTON),
            _poll(DEFEAT_TITLE),
        ],
    ),
    _scenario(
        "boss_without_formation_uses_quick_deploy",
        [
            *_lost_visit("15-60"),
            *_lost_visit("15-60"),
            _prep("15-60", True),
        ],
    ),
    _scenario(
        "incomplete_and_blocked_formations",
        [
            _prep("15-50"),
            _fight(),
            _defeat(),
            *_lost_visit("15-50"),
            *_lost_visit("15-50"),
            *_lost_visit("15-50"),
            _prep("15-50", True),
        ],
        formations={"15-50": 4},
        deploy_results=[
            {"count": 10, "needed": 15, "blocked": False},
            {"count": 15, "needed": 15, "blocked": False},
            {"count": 3, "needed": 5, "blocked": True},
            {"count": 15, "needed": 15, "blocked": False},
        ],
    ),
    _scenario(
        "last_formation_incomplete_stops",
        [_prep("15-50")],
        formations={"15-50": 1},
        deploy_results=[{"count": 12, "needed": 15, "blocked": False}],
    ),
    _scenario(
        "kept_field_needs_units",
        [
            _prep("15-50"),
            _fight(),
            _victory(),
            _poll(STAGE_MAP_MARKER),
            _prep("15-51", counter=0),
            _prep("15-51", counter=0),
            _fight(),
            _poll(VICTORY_TITLE),
        ],
        formations={"15-50": 1, "15-51": 1},
        settings={"keep_formation_after_win": True},
    ),
    _scenario(
        "last_formation_blocked_stops",
        [_prep("15-50")],
        formations={"15-50": 1},
        deploy_results=[{"count": 5, "needed": 5, "blocked": True}],
    ),
    _scenario(
        "nothing_deployed_stops",
        [_prep("15-50")],
        formations={"15-50": 2},
        deploy_results=[{"count": 0, "needed": 0, "blocked": False}],
    ),
)

E2E_SCENARIOS = (
    {
        "name": "golden_screens_win_then_boss_lost",
        "settings": SETTINGS,
        "formations": {"15-50": 1},
        "screens": [
            "camp_screen.png",
            "stage_map_screen.png",
            "prep_screen_auto_fight.png",
            "prep_screen_auto_fight.png",
            "battle_screen.png",
            "victory_screen.png",
            "map_after_victory.png",
            "prep_screen_cleared.png",
            "battle_screen.png",
            "defeat_screen.png",
            "prep_screen_report.png",
            "battle_screen.png",
            "defeat_screen.png",
            "prep_screen_report.png",
        ],
    },
    {
        "name": "golden_screens_kept_field",
        "settings": dict(SETTINGS, keep_formation_after_win=True),
        "formations": {"15-50": 1, "15-51": 1},
        "screens": [
            "prep_screen_deployed.png",
            "battle_screen.png",
            "victory_screen.png",
            "stage_map_screen.png",
            "prep_screen_auto_fight.png",
            "battle_screen.png",
            "defeat_screen.png",
        ],
    },
)


class _Bot(AutoBattleMixin):
    device = None
    settings = None

    def _tap_common_button(self) -> bool:
        return ClashOfCritters._tap_common_button(self)


class _Records(logging.Handler):
    def __init__(self) -> None:
        super().__init__(logging.INFO)
        self.lines: list[list[str]] = []

    def emit(self, record: logging.LogRecord) -> None:
        self.lines.append([record.levelname, record.getMessage()])


def _settings(values: dict) -> Settings:
    settings = Settings()
    for key, value in values.items():
        setattr(settings.auto_battle, key, value)
    return settings


def _formation(stage: StageId, index: int) -> Formation:
    unit = FormationUnit(1, 1, "fire-3", f"fire-3-{index + 1}", index + 1, False)
    return Formation(stage, (unit,), index=index)


class Script:
    """The clock, sleeps, calls and formations shared by both kinds of run."""

    def __init__(self, scenario: dict) -> None:
        self.formations = scenario["formations"]
        self.results = list(scenario.get("deploy_results", []))
        self.index = 0
        self.steps = 0
        self.now = 0.0
        self.sleeps: list[float] = []
        self.calls: list[list] = []

    def sleep(self, seconds: float) -> None:
        """Advance the clock and the screen."""
        self.sleeps.append(seconds)
        self.now += seconds
        self.index += 1
        if self.index > MAX_POLLS:
            raise RuntimeError("the auto battle did not stop")

    def step_started(self) -> bool:
        """Count a step of the loop (each one asks whether the game runs)."""
        self.steps += 1
        return True

    def tap(self, target: object, log: bool = True) -> None:
        """Record a tap at the centre of a match or at a point."""
        self.calls.append(["tap", target.x, target.y])

    def start_game(self) -> None:
        """Record a game start."""
        self.calls.append(["start_game"])

    def load(self, _api: object, stage: StageId) -> tuple[Formation, ...]:
        """The formations of a stage."""
        self.calls.append(["load_formations", str(stage)])
        count = self.formations.get(str(stage), 0)
        return tuple(_formation(stage, i) for i in range(count))

    def deploy(self, formation: Formation) -> DeployResult:
        """Record a deploy call and give the scripted result."""
        self.calls.append(["deploy", str(formation.stage), formation.index])
        result = self.results.pop(0) if self.results else DEFAULT_DEPLOY
        return DeployResult(result["count"], result["needed"], result["blocked"])


class ScriptedScreens(Script):
    """Polls that say which templates show and what the reads return."""

    def __init__(self, scenario: dict) -> None:
        super().__init__(scenario)
        self.polls = scenario["polls"]

    def poll(self) -> dict:
        """The poll in progress (the last one repeats)."""
        return self.polls[min(self.index, len(self.polls) - 1)]

    def find(self, templates: list[str], **_: object) -> SimpleNamespace | None:
        """The first wanted template that shows."""
        self.calls.append(["find", list(templates)])
        shown = self.poll()["templates"]
        for template in templates:
            if template in shown:
                x, y = POINTS[template]
                return SimpleNamespace(template=template, x=x, y=y)
        return None

    def running(self) -> bool:
        """Whether the game runs."""
        self.calls.append(["is_game_running"])
        self.step_started()
        return self.poll()["running"]

    def read_stage(self) -> StageId | None:
        """The stage label."""
        self.calls.append(["read_stage"])
        stage = self.poll()["stage"]
        return None if stage is None else parse_stage(stage)

    def read_counter(self) -> int | None:
        """The deployed counter."""
        self.calls.append(["read_counter"])
        return self.poll()["counter"]


class GoldenScreens(Script):
    """Golden screens, one per poll, read by the bot itself."""

    def __init__(self, scenario: dict) -> None:
        super().__init__(scenario)
        self.screens = scenario["screens"]

    def screenshot(self) -> np.ndarray:
        """The screen of the poll in progress (the last one repeats)."""
        name = self.screens[min(self.index, len(self.screens) - 1)]
        return _read(name)


def _read(name: str) -> np.ndarray:
    image = cv2.imread(str(SCREENS / name))
    if image is None:
        raise FileNotFoundError(name)
    return image


def _run(bot: _Bot, script: Script) -> list[list[str]]:
    records = _Records()
    root = logging.getLogger()
    level = root.level
    root.addHandler(records)
    root.setLevel(logging.INFO)
    try:
        with (
            patch.object(auto_battle, "sleep", script.sleep),
            patch.object(auto_battle, "monotonic", lambda: script.now),
            patch.object(auto_battle, "get_api", lambda: None),
            patch.object(auto_battle, "load_formations", script.load),
        ):
            bot._run_auto_battle()
    finally:
        root.removeHandler(records)
        root.setLevel(level)
    return records.lines


def _base_bot(script: Script, settings: dict) -> _Bot:
    bot = object.__new__(_Bot)
    bot.settings = _settings(settings)
    bot.open_eyes = lambda device_streaming=True: None
    bot.tap = script.tap
    bot.start_game = script.start_game
    bot._deploy_formation = script.deploy
    return bot


def scripted_case(scenario: dict) -> dict:
    """Run ``_run_auto_battle`` on the scripted polls of a scenario."""
    script = ScriptedScreens(scenario)
    bot = _base_bot(script, scenario["settings"])
    bot.find_any_template = script.find
    bot.is_game_running = script.running
    bot._read_stage = script.read_stage
    bot._read_deployed_count = script.read_counter
    logs = _run(bot, script)
    return {
        **scenario,
        "calls": script.calls,
        "sleeps": script.sleeps,
        "steps": script.steps,
        "logs": logs,
    }


def golden_case(scenario: dict) -> dict:
    """Run ``_run_auto_battle`` on golden screens with real matching and OCR."""
    script = GoldenScreens(scenario)
    bot = _base_bot(script, scenario["settings"])
    bot.template_dir = TEMPLATE_DIR
    bot.default_threshold = ConfidenceValue("90%")
    bot.get_screenshot = script.screenshot
    bot.is_game_running = script.step_started
    logs = _run(bot, script)
    return {
        **scenario,
        "calls": script.calls,
        "sleeps": script.sleeps,
        "steps": script.steps,
        "logs": logs,
    }


def lookup_cases() -> list[dict]:
    """``find_any_template`` of every lookup of the loop on the golden screens."""
    bot = object.__new__(_Bot)
    bot.template_dir = TEMPLATE_DIR
    bot.default_threshold = ConfidenceValue("90%")
    cases = []
    for screen in LOOKUP_SCREENS:
        image = _read(screen)
        bot.get_screenshot = lambda image=image: image
        for templates in LOOKUPS:
            hit = bot.find_any_template(templates)
            cases.append(
                {
                    "id": f"{screen}/{'+'.join(templates)}",
                    "screen": screen,
                    "templates": templates,
                    "found": None if hit is None else [hit.template, hit.x, hit.y],
                }
            )
    return cases


def main() -> None:
    """Write ``data/auto_battle.json``."""
    out = {
        "points": POINTS,
        "scripted": [scripted_case(s) for s in SCENARIOS],
        "golden": [golden_case(s) for s in E2E_SCENARIOS],
        "lookups": lookup_cases(),
    }
    (DATA / "auto_battle.json").write_text(
        json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    print({k: len(v) for k, v in out.items()})


if __name__ == "__main__":
    main()
