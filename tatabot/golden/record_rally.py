"""Record the auto rally behaviour into ``data/rally.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_rally.py``.
The bot's own ``RallyMixin._auto_rally`` runs on scripted screens; only the input
and output are replaced: what the screen shows, taps, swipes, sleeps and the clock.
The screen is a small state machine: a tap on a listed point, a swipe or a number
of sleeps moves it to another state. A scripted state says which templates, card
titles, list buttons and colour buttons show, and every lookup is recorded. A
golden state shows a real screen that the bot reads with its own template matching
and colour tests; only taps and swipes are recorded then.
"""

import json
from contextlib import ExitStack
import logging
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import cv2
import numpy as np
from adb_auto_player.exceptions import GameTimeoutError
from adb_auto_player.game import _template_mixin
from adb_auto_player.games.clash_of_critters import rally
from adb_auto_player.games.clash_of_critters.main import (
    _COMMON_BUTTONS,
    CAMP_TAB,
    PINBALL_TAB,
    ClashOfCritters,
)
from adb_auto_player.games.clash_of_critters.rally import (
    RALLY_CONFIRM_BUTTON,
    RALLY_JOIN_BUTTON,
    RALLY_LIST_TITLE,
    RALLY_MAP_CLOSE,
    RALLY_MEGAPHONE,
    RALLY_PENDING_BUTTON,
    RALLY_STATUS_FULL,
    RALLY_STATUS_JOINED,
    RALLY_STATUS_WAITING,
    RallyMixin,
)
from adb_auto_player.games.clash_of_critters.settings import RallySettings
from adb_auto_player.models import ConfidenceValue
from adb_auto_player.models.image_manipulation import CropRegions

GOLDEN = Path(__file__).resolve().parent
REPO = GOLDEN.parents[1]
DATA = GOLDEN / "data"
SCREENS = DATA / "screens"
TEMPLATE_DIR = REPO / "src-tauri/src-python/adb_auto_player/games/clash_of_critters"
TEMPLATE_DIR = TEMPLATE_DIR / "templates"
MAX_SLEEPS = 600
DEFAULT_THRESHOLD = 0.9
WIDTH, HEIGHT = 1080, 1920
OPEN_ALL_BUTTON, OK_BUTTON, MORE_GROUP_BUTTON = _COMMON_BUTTONS

POINTS = {
    RALLY_MEGAPHONE: [437, 1725],
    RALLY_MAP_CLOSE: [540, 1845],
    RALLY_JOIN_BUTTON: [620, 1808],
    RALLY_PENDING_BUTTON: [620, 1807],
    RALLY_LIST_TITLE: [262, 302],
    RALLY_CONFIRM_BUTTON: [538, 1602],
    PINBALL_TAB: [970, 1822],
    CAMP_TAB: [975, 1845],
    OPEN_ALL_BUTTON: [796, 1712],
    OK_BUTTON: [543, 1770],
    MORE_GROUP_BUTTON: [542, 1712],
}

SETTINGS = {
    "poll_seconds": 2,
    "rejoin_cooldown_seconds": 60,
    "screen_timeout_seconds": 5,
    "idle_limit_seconds": 30,
    "max_scroll_steps": 0,
}

HUNT = "540,1820"
CLOSE = "540,1845"
BACK = "85,1800"
CONFIRM = "538,1602"
CONFIRM_BY_COLOUR = "540,1600"
REVEAL = "540,1710"
JOIN = "620,1808"
PINBALL = "970,1822"


def _card(x: int, y: int, label: str | None = None) -> list:
    return [x, y, 150, 80, label]


def _tap_of(card: list) -> str:
    x, y, w, h, _ = card
    return f"{x + w // 2},{y + h + 35}"


def _home(after: int = 3) -> dict:
    return {"templates": [CAMP_TAB], "after": [after, "unknown"]}


def _scenario(name: str, start: str, states: dict, **settings: int) -> dict:
    values = dict(SETTINGS)
    values.update(settings)
    states = {"unknown": {}, **states}
    return {"name": name, "settings": values, "start": start, "states": states}


def _mega(to: str = "map") -> dict:
    return {"templates": [CAMP_TAB, RALLY_MEGAPHONE], "taps": {HUNT: to}}


OPEN_CARD = _card(500, 700)
WAITING_CARDS = [_card(300, 300 + 250 * i, RALLY_STATUS_WAITING) for i in range(4)]
LIST_STATES = {
    f"list{count}": {
        "templates": [RALLY_LIST_TITLE, RALLY_MAP_CLOSE],
        "list_buttons": [[840, 600 + 100 * i] for i in range(count)],
        "taps": {"840,600": f"list{max(count - 1, 0)}", CLOSE: "map_back"},
    }
    for count in range(11)
}

SCENARIOS = (
    _scenario(
        "startup_clears_popup_rewards_then_map",
        "popup",
        {
            "popup": {
                "templates": [RALLY_CONFIRM_BUTTON, RALLY_MAP_CLOSE],
                "taps": {CONFIRM: "reveal"},
            },
            "reveal": {
                "templates": [RALLY_MAP_CLOSE],
                "reveal": True,
                "taps": {REVEAL: "ok"},
            },
            "ok": {"templates": [OK_BUTTON], "taps": {"543,1770": "map"}},
            "map": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(4),
        },
    ),
    _scenario(
        "visit_joins_an_open_card",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "join"},
            },
            "join": {"templates": [RALLY_JOIN_BUTTON], "taps": {JOIN: "pending"}},
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map2"}},
            "map2": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [_card(500, 700, RALLY_STATUS_JOINED)],
                "taps": {CLOSE: "home"},
            },
            "home": _home(),
        },
    ),
    _scenario(
        "joined_and_full_cards_are_skipped",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [
                    _card(300, 400, RALLY_STATUS_FULL),
                    _card(500, 900, RALLY_STATUS_JOINED),
                ],
                "taps": {CLOSE: "home"},
            },
            "home": _home(),
        },
    ),
    _scenario(
        "waiting_cards_tried_three_times",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": WAITING_CARDS,
                "taps": {
                    **{_tap_of(card): "pending" for card in WAITING_CARDS},
                    CLOSE: "home",
                },
            },
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "home": _home(),
        },
    ),
    _scenario(
        "second_card_joins_after_the_leader_wait",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [
                    _card(300, 1480),
                    _card(600, 900),
                    _card(200, 400, RALLY_STATUS_WAITING),
                ],
                "taps": {
                    _tap_of(_card(200, 400)): "pending",
                    _tap_of(_card(600, 900)): "join",
                    CLOSE: "home",
                },
            },
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "join": {"templates": [RALLY_JOIN_BUTTON], "taps": {JOIN: "joined"}},
            "joined": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "home": _home(),
        },
    ),
    _scenario(
        "list_screen_stops_at_8_presses",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "list8"},
            },
            **LIST_STATES,
            "map_back": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(),
        },
    ),
    _scenario(
        "list_with_more_rows_than_presses_is_not_pressed",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "list10"},
            },
            **LIST_STATES,
            "map_back": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(),
        },
    ),
    _scenario(
        "list_press_that_does_not_shrink_and_a_title_that_stays",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "list"},
            },
            "list": {
                "templates": [RALLY_LIST_TITLE, RALLY_MAP_CLOSE],
                "list_buttons": [[840, 655]],
                "after": [12, "home"],
            },
            "home": _home(),
        },
    ),
    _scenario(
        "join_screen_pending_goes_back",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [_card(500, 700, RALLY_STATUS_WAITING)],
                "taps": {_tap_of(OPEN_CARD): "pending", CLOSE: "home"},
            },
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "home": _home(),
        },
    ),
    _scenario(
        "map_still_loading_waits_for_the_cards",
        "mega",
        {
            "mega": _mega("loading"),
            "loading": {"templates": [RALLY_MAP_CLOSE], "after": [3, "map"]},
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "pending", CLOSE: "home"},
            },
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "home": _home(),
        },
        max_scroll_steps=8,
    ),
    _scenario(
        "empty_map_swipes_a_spiral",
        "mega",
        {
            "mega": _mega("view1"),
            "view1": {
                "templates": [RALLY_MAP_CLOSE],
                "swipe": "view2",
            },
            "view2": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [_card(500, 700, RALLY_STATUS_FULL)],
                "swipe": "view3",
            },
            "view3": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "join", CLOSE: "home"},
            },
            "join": {"templates": [RALLY_JOIN_BUTTON], "taps": {JOIN: "pending"}},
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "view3"}},
            "home": _home(),
        },
        max_scroll_steps=8,
    ),
    _scenario(
        "no_card_in_any_view",
        "mega",
        {
            "mega": _mega("view"),
            "view": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(),
        },
        max_scroll_steps=3,
    ),
    _scenario(
        "cooldown_gate_counts_from_the_end_of_the_visit",
        "mega",
        {"mega": {"templates": [CAMP_TAB, RALLY_MEGAPHONE], "after": [70, "unknown"]}},
    ),
    _scenario(
        "idle_stop_on_the_pinball_screen",
        "home",
        {"home": _home(5)},
    ),
    _scenario(
        "recovery_join_screen_left_open_and_camp_screen",
        "pending",
        {
            "pending": {"templates": [RALLY_PENDING_BUTTON], "taps": {BACK: "map"}},
            "map": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "camp"}},
            "camp": {"templates": [PINBALL_TAB], "taps": {PINBALL: "pinball"}},
            "pinball": {"templates": [CAMP_TAB], "after": [2, "camp2"]},
            "camp2": {"templates": [PINBALL_TAB], "taps": {PINBALL: "home"}},
            "home": _home(),
        },
    ),
    _scenario(
        "map_still_open_after_the_visit_is_closed_again",
        "mega",
        {
            "mega": _mega(),
            "map": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "stuck"}},
            "stuck": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(),
        },
    ),
    _scenario(
        "map_does_not_come_back",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "pending"},
            },
            "pending": {"templates": [RALLY_PENDING_BUTTON], "after": [30, "home"]},
            "home": _home(),
        },
    ),
    _scenario(
        "unknown_join_screen_times_out",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "blank", CLOSE: "home"},
            },
            "blank": {"taps": {BACK: "map"}},
            "home": _home(),
        },
    ),
    _scenario(
        "join_screen_does_not_change",
        "mega",
        {
            "mega": _mega(),
            "map": {
                "templates": [RALLY_MAP_CLOSE],
                "titles": [OPEN_CARD],
                "taps": {_tap_of(OPEN_CARD): "join", CLOSE: "home"},
            },
            "join": {"templates": [RALLY_JOIN_BUTTON], "taps": {BACK: "map"}},
            "home": _home(),
        },
    ),
    _scenario(
        "map_does_not_open",
        "mega",
        {
            "mega": {"templates": [CAMP_TAB, RALLY_MEGAPHONE], "after": [12, "home"]},
            "home": _home(),
        },
    ),
    _scenario(
        "popups_and_buttons_in_the_loop",
        "home",
        {
            "home": {"templates": [CAMP_TAB], "after": [2, "lime"]},
            "lime": {"lime": True, "taps": {CONFIRM_BY_COLOUR: "popup"}},
            "popup": {
                "templates": [RALLY_CONFIRM_BUTTON, RALLY_MAP_CLOSE],
                "taps": {CONFIRM: "reveal"},
            },
            "reveal": {"reveal": True, "taps": {REVEAL: "more"}},
            "more": {"templates": [MORE_GROUP_BUTTON], "taps": {"542,1712": "end"}},
            "end": _home(),
        },
    ),
    _scenario(
        "startup_without_a_home_screen_fails",
        "unknown",
        {},
    ),
    _scenario(
        "map_left_open_at_startup",
        "map",
        {
            "map": {"templates": [RALLY_MAP_CLOSE], "taps": {CLOSE: "home"}},
            "home": _home(),
        },
    ),
)

GOLDEN_SCENARIOS = (
    {
        "name": "golden_visit_joins_a_waiting_card",
        "settings": dict(SETTINGS, max_scroll_steps=2),
        "start": "pinball",
        "states": {
            "pinball": {"screen": "rally-1.png", "taps": {HUNT: "map"}},
            "map": {"screen": "rally-4.png", "taps": {"593,448": "join"}},
            "join": {"screen": "rally-5.png", "taps": {JOIN: "pending"}},
            "pending": {"screen": "rally-6.png", "taps": {BACK: "map2"}},
            "map2": {"screen": "rally-3.png", "taps": {CLOSE: "home"}},
            "home": {"screen": "rally-1.png", "after": [3, "end"]},
            "end": {"screen": "battle_screen.png"},
        },
    },
    {
        "name": "golden_startup_popup_then_list_screen",
        "settings": dict(SETTINGS, max_scroll_steps=2),
        "start": "popup",
        "states": {
            "popup": {"screen": "rally-10.png", "taps": {CONFIRM: "reveal"}},
            "reveal": {"screen": "rally-11.png", "taps": {REVEAL: "map"}},
            "map": {"screen": "rally-2.png", "taps": {CLOSE: "pinball"}},
            "pinball": {"screen": "rally-1.png", "taps": {HUNT: "map2"}},
            "map2": {"screen": "rally-2.png", "taps": {"574,1108": "list"}},
            "list": {"screen": "rally-7.png", "taps": {"838,656": "list2"}},
            "list2": {"screen": "rally-8.png", "taps": {CLOSE: "map3"}},
            "map3": {"screen": "rally-2.png", "taps": {CLOSE: "home"}},
            "home": {"screen": "rally-1.png", "after": [3, "end"]},
            "end": {"screen": "battle_screen.png"},
        },
    },
    {
        "name": "golden_pending_then_scroll_then_join",
        "settings": dict(SETTINGS, max_scroll_steps=2),
        "start": "pinball",
        "states": {
            "pinball": {"screen": "rally-1.png", "taps": {HUNT: "map"}},
            "map": {
                "screen": "rally-3.png",
                "taps": {"788,1151": "pending"},
                "swipe": "map4",
            },
            "pending": {"screen": "rally-6.png", "taps": {BACK: "map"}},
            "map4": {"screen": "rally-4.png", "taps": {"593,448": "join"}},
            "join": {"screen": "rally-5.png", "taps": {JOIN: "joined"}},
            "joined": {"screen": "rally-6.png", "taps": {BACK: "map5"}},
            "map5": {"screen": "rally-4.png", "taps": {CLOSE: "home"}},
            "home": {"screen": "camp_screen.png", "taps": {PINBALL: "pinball2"}},
            "pinball2": {"screen": "rally-1.png", "after": [4, "end"]},
            "end": {"screen": "battle_screen.png"},
        },
    },
)


PINBALL_SCENARIOS = (
    {
        "name": "pinball_screen_stays",
        "settings": SETTINGS,
        "start": "pinball",
        "states": {"pinball": {"screen": "rally-1.png"}},
    },
    {
        "name": "camp_screen_taps_the_pinball_tab",
        "settings": SETTINGS,
        "start": "camp",
        "states": {
            "camp": {"screen": "camp_screen.png", "taps": {PINBALL: "pinball"}},
            "pinball": {"screen": "rally-1.png"},
        },
    },
    {
        "name": "pinball_screen_does_not_open",
        "settings": SETTINGS,
        "start": "camp",
        "states": {"camp": {"screen": "camp_screen.png"}},
    },
    {
        "name": "no_home_screen",
        "settings": SETTINGS,
        "start": "map",
        "states": {"map": {"screen": "rally-2.png"}},
    },
)


class _Bot(RallyMixin):
    device = None
    settings = None

    def _tap_common_button(self) -> bool:
        return ClashOfCritters._tap_common_button(self)

    def _open_pinball_screen(self) -> None:
        ClashOfCritters._open_pinball_screen(self)


class _Records(logging.Handler):
    def __init__(self) -> None:
        super().__init__(logging.INFO)
        self.lines: list[list[str]] = []

    def emit(self, record: logging.LogRecord) -> None:
        self.lines.append([record.levelname, record.getMessage()])


def _crop_list(crop_regions: CropRegions) -> list[int] | None:
    values = [
        crop_regions.left.value,
        crop_regions.right.value,
        crop_regions.top.value,
        crop_regions.bottom.value,
    ]
    if all(value == 0 for value in values):
        return None
    return [int(value) for value in values]


def _threshold(threshold: object) -> float | None:
    if threshold is None:
        return None
    value = float(threshold)
    return None if value == DEFAULT_THRESHOLD else round(value, 3)


def _label_crop(x: int, y: int, w: int, h: int) -> list[int]:
    return [
        max(0, x - 30),
        max(0, WIDTH - (x + w + 30)),
        y + h + 5,
        max(0, HEIGHT - (y + h + 55)),
    ]


def _match(template: str, x: int, y: int) -> SimpleNamespace:
    return SimpleNamespace(template=template, x=x, y=y)


class Machine:
    """The states of the screen, the clock and every recorded call."""

    def __init__(self, scenario: dict) -> None:
        self.states = scenario["states"]
        self.state = scenario["start"]
        self.waited = 0
        self.now = 0.0
        self.sleeps: list[float] = []
        self.calls: list[list] = []
        self.visits = 0

    def current(self) -> dict:
        """The state shown now."""
        return self.states[self.state]

    def _go(self, name: str | None) -> None:
        if name is not None:
            self.state = name
            self.waited = 0

    def sleep(self, seconds: float) -> None:
        """Advance the clock; a state may change after some sleeps."""
        self.sleeps.append(seconds)
        self.now += seconds
        self.waited += 1
        after = self.current().get("after")
        if after is not None and self.waited >= after[0]:
            self._go(after[1])
        if len(self.sleeps) > MAX_SLEEPS:
            raise RuntimeError("the auto rally did not stop")

    def tap(self, target: object, log: bool = True) -> None:
        """Record a tap; a listed point changes the state."""
        self.calls.append(["tap", target.x, target.y])
        self._go(self.current().get("taps", {}).get(f"{target.x},{target.y}"))

    def swipe(self, start: object, end: object, duration: float) -> None:
        """Record a swipe; a state may change on it."""
        self.calls.append(["swipe", start.x, start.y, end.x, end.y, duration])
        self._go(self.current().get("swipe"))


class Scripted(Machine):
    """States that list what shows; every lookup is recorded."""

    def screenshot(self) -> SimpleNamespace:
        """The state, standing for its screenshot (only its size is read)."""
        return SimpleNamespace(state=self.state, shape=(HEIGHT, WIDTH, 3))

    def find(
        self,
        templates: list[str],
        threshold: object = None,
        crop_regions: CropRegions = CropRegions(),
        **_: object,
    ) -> SimpleNamespace | None:
        """The first wanted template that shows (a label under a title)."""
        crop = _crop_list(crop_regions)
        self.calls.append(["find", list(templates), _threshold(threshold), crop])
        state = self.current()
        if crop is not None:
            for x, y, w, h, label in state.get("titles", []):
                if label in templates and crop == _label_crop(x, y, w, h):
                    return _match(label, x, y)
            return None
        for template in templates:
            if template in state.get("templates", []):
                x, y = POINTS[template]
                return _match(template, x, y)
        return None

    def find_one(self, template: str, **options: object) -> SimpleNamespace | None:
        """``game_find_template_match`` through ``find``."""
        return self.find([template], **options)

    def find_all(self, template: str, **_: object) -> list[SimpleNamespace]:
        """Every list button of the state."""
        self.calls.append(["find_all", template])
        return [
            _match(template, x, y) for x, y in self.current().get("list_buttons", [])
        ]

    def titles(self, _screenshot: object) -> list[tuple[int, int, int, int]]:
        """The card titles of the state."""
        self.calls.append(["titles"])
        return [tuple(t[:4]) for t in self.current().get("titles", [])]

    def lime(self, _screenshot: object) -> bool:
        """Whether the lime Xác Nhận shows."""
        self.calls.append(["lime"])
        return bool(self.current().get("lime", False))

    def reveal(self, _screenshot: object) -> bool:
        """Whether the lime Mở Thêm Nhóm shows."""
        self.calls.append(["reveal"])
        return bool(self.current().get("reveal", False))


class Golden(Machine):
    """States that show a golden screen."""

    def __init__(self, scenario: dict) -> None:
        super().__init__(scenario)
        self.images: dict[str, np.ndarray] = {}

    def screenshot(self) -> np.ndarray:
        """The golden screen of the state."""
        name = self.current()["screen"]
        if name not in self.images:
            image = cv2.imread(str(SCREENS / name))
            if image is None:
                raise FileNotFoundError(name)
            self.images[name] = image
        return self.images[name]


def _bot(machine: Machine, settings: dict) -> _Bot:
    bot = object.__new__(_Bot)
    bot.settings = SimpleNamespace(rally=RallySettings(**settings))
    bot.template_dir = TEMPLATE_DIR
    bot.default_threshold = ConfidenceValue("90%")
    bot.device = SimpleNamespace(swipe=machine.swipe)
    bot._apply_vertical_offset = lambda point: point
    bot.tap = machine.tap
    bot.get_screenshot = machine.screenshot

    def visit() -> None:
        machine.visits += 1
        RallyMixin._rally_visit(bot)

    bot._rally_visit = visit
    return bot


def _run(bot: _Bot, machine: Machine, extra: list, action: str = "_auto_rally") -> dict:
    records = _Records()
    root = logging.getLogger()
    level = root.level
    root.addHandler(records)
    root.setLevel(logging.INFO)
    error = None
    try:
        with ExitStack() as stack:
            for patcher in (
                patch.object(rally, "sleep", machine.sleep),
                patch.object(rally, "monotonic", lambda: machine.now),
                patch.object(_template_mixin, "sleep", machine.sleep),
                patch.object(_template_mixin, "monotonic", lambda: machine.now),
                *extra,
            ):
                stack.enter_context(patcher)
            getattr(bot, action)()
    except GameTimeoutError as caught:
        error = str(caught)
    finally:
        root.removeHandler(records)
        root.setLevel(level)
    return {
        "calls": machine.calls,
        "sleeps": machine.sleeps,
        "logs": records.lines,
        "outcome": {"visits": machine.visits, "error": error},
    }


def scripted_case(scenario: dict) -> dict:
    """Run ``_auto_rally`` on the scripted states of a scenario."""
    machine = Scripted(scenario)
    bot = _bot(machine, scenario["settings"])
    bot.find_any_template = machine.find
    bot.game_find_template_match = machine.find_one
    bot.find_all_template_matches = machine.find_all
    extra = [
        patch.object(rally, "find_card_titles", machine.titles),
        patch.object(rally, "confirm_button_shown", machine.lime),
        patch.object(rally, "more_group_reveal_shown", machine.reveal),
    ]
    return {**scenario, **_run(bot, machine, extra)}


def golden_case(scenario: dict) -> dict:
    """Run ``_auto_rally`` on golden screens with real matching and colour tests."""
    machine = Golden(scenario)
    bot = _bot(machine, scenario["settings"])
    return {**scenario, **_run(bot, machine, [])}


def pinball_case(scenario: dict) -> dict:
    """Run ``_open_pinball_screen`` alone on golden screens."""
    machine = Golden(scenario)
    bot = _bot(machine, scenario["settings"])
    return {**scenario, **_run(bot, machine, [], "_open_pinball_screen")}


def screen_cases() -> list[dict]:
    """What the colour tests and the card reader see on each golden screen."""
    bot = object.__new__(_Bot)
    bot.settings = SimpleNamespace(rally=RallySettings(**SETTINGS))
    bot.template_dir = TEMPLATE_DIR
    bot.default_threshold = ConfidenceValue("90%")
    cases = []
    for path in sorted(SCREENS.glob("*.png")):
        image = cv2.imread(str(path))
        bot.get_screenshot = lambda image=image: image
        cards = bot._read_rally_cards()
        cases.append(
            {
                "screen": path.name,
                "titles": [list(t) for t in rally.find_card_titles(image)],
                "confirm": rally.confirm_button_shown(image),
                "reveal": rally.more_group_reveal_shown(image),
                "cards": [[c.x, c.y, str(c.status)] for c in cards],
            }
        )
    return cases


def main() -> None:
    """Write ``data/rally.json``."""
    out = {
        "points": POINTS,
        "scripted": [scripted_case(s) for s in SCENARIOS],
        "golden": [golden_case(s) for s in GOLDEN_SCENARIOS],
        "pinball": [pinball_case(s) for s in PINBALL_SCENARIOS],
        "screens": screen_cases(),
    }
    (DATA / "rally.json").write_text(
        json.dumps(out, indent=1, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    for case in out["scripted"] + out["golden"] + out["pinball"]:
        print(
            case["name"],
            len(case["calls"]),
            len(case["sleeps"]),
            case["outcome"],
            [line[1] for line in case["logs"]],
        )


if __name__ == "__main__":
    main()
