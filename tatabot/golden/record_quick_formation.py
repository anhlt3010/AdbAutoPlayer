"""Record the quick deploy behaviour into ``data/quick_formation.json``.

Run from ``src-tauri/``: ``uv run python ../tatabot/golden/record_quick_formation.py``.
A fake device serves synthetic game processes (an ELF export, a Lua 5.4 heap with
the preparation screen class and its parents). Every output is produced by the bot's
own ``quick_formation`` code; the memory images are written next to the json.
"""

import base64
import json
import logging
import re
import struct
import tempfile
from pathlib import Path
from unittest.mock import MagicMock

from adb_auto_player.games.clash_of_critters import deploy
from adb_auto_player.games.clash_of_critters.battle_layout import BATTLE_LAYOUT
from adb_auto_player.games.clash_of_critters.formation import (
    Formation,
    FormationUnit,
    StageId,
)
from adb_auto_player.games.clash_of_critters.quick_formation import (
    VERIFIED_VERSIONS,
    DeployResult,
    GameVersion,
    QuickDeployer,
    QuickDeployError,
    RootUnavailable,
    TatariMap,
    UnsupportedBuild,
    cell_for,
)
from adb_auto_player.games.clash_of_critters.quick_formation import luabc as bc
from adb_auto_player.games.clash_of_critters.quick_formation.gameinfo import (
    parse_apk_version,
    parse_resource_version,
)
from adb_auto_player.games.clash_of_critters.quick_formation.luastate import (
    LuaState,
    Proto,
    _exported_address,
    locate_lua_state,
)
from adb_auto_player.games.clash_of_critters.quick_formation.mapping import (
    build_rank_mapping,
)
from adb_auto_player.games.clash_of_critters.quick_formation.memory import (
    PACKAGE,
    DeviceMemory,
)
from adb_auto_player.games.clash_of_critters.quick_formation.patcher import (
    AUTO_LINEUP,
    MODULE,
    FormationPatcher,
    build_code,
    looks_patched,
    make_plan,
    max_code_size,
)

GOLDEN = Path(__file__).resolve().parent
DATA = GOLDEN / "data"
FIXTURES = DATA / "quick_formation"

BASE = 0x10000
IMAGE_SIZE = 0x6000
MAX_CODE = 87
DATA_PAGE = BASE + 0x2000
HEAP = BASE + 0x2100
SLOT = DATA_PAGE + 0x80
LONG_STRING = 40
SIMPLE_TAGS = {None: 0, True: 0x11, False: 0x01}
PID = "4242"
RESTARTED_PID = "5151"
SU_FORMS = ("su -c", "su 0 sh -c", "su root -c")
NO_SU = "/system/bin/sh: su: inaccessible or not found\n"
BAD_SU = "su: invalid uid/gid '-c'\n"
LIB = f"/data/app/~~q1/{PACKAGE}-2/lib/arm64/libigame.so"
MAPS = "\n".join(
    [
        f"{BASE:08x}-{BASE + 0x2000:08x} r-xp 00000000 fd:21 7341  {LIB}",
        f"{DATA_PAGE:08x}-{DATA_PAGE + 0x1000:08x} rw-p 00002000 fd:21 7341  {LIB}",
        f"{BASE + 0x3000:08x}-{BASE + IMAGE_SIZE:08x} rw-p 00000000 00:00 0  "
        "[anon:scudo:primary]",
        "00030000-00040000 r--p 00000000 fd:21 7342  /data/app/other/libigame.so",
        "00050000-00051000 ---p 00000000 00:00 0",
        "garbage line",
    ]
)
CONSTS_0_52 = [
    None,
    "OnClickClearAllUnit",
    "CheckUnitFull",
    "battleController",
    "GetEnemyElementInfoByLine",
    "GetAutoPetList",
    "GetDeployGridsArea",
    "GetCanDeployCount",
    "width",
    "Mathf",
    "Ceil",
    "Min",
    "x",
    "height",
    "table",
    "sort",
    "GetPositionType",
    "Front",
    "table",
    "insert",
    "AutoLineupDeployByPosition",
    "AutoLineupFillRemaining",
]
CONSTS_0_51 = [
    None,
    "OnClickClearAllUnit",
    "CheckUnitFull",
    7,
    0.5,
    "GetAutoPetList",
    True,
    False,
    ("table",),
    "ipairs",
    "BuildAutoLineupGSDict",
    "pos",
    -3,
    "a long constant name that is stored as a long string",
    "unit",
    "tid",
    "AddUnitToGrid",
    "AutoLineupAddUnit",
]


def _python_class(error: BaseException) -> str:
    return type(error).__name__


def _error_json(error: BaseException) -> dict:
    return {"class": _python_class(error), "message": str(error)}


def _original_code(size: int) -> list[int]:
    pattern = [
        bc.abc("EQK", 1, 0, 0, 1),
        bc.sj("JMP", 1),
        bc.abx("LOADK", 2, 3),
        bc.abc("GETFIELD", 3, 0, 5),
        bc.abc("SELF", 4, 0, 1, 1),
        bc.asbx("LOADI", 5, -3),
        bc.abc("GETTABUP", 6, 0, 2),
        bc.abc("CALL", 4, 2, 1),
        0x7F,
        bc.sj("JMP", -4),
        bc.abx("LOADK", 1, 99),
        bc.abc("SELF", 7, 0, 9, 0),
    ]
    words = [pattern[i % len(pattern)] for i in range(size - 1)]
    return [*words, bc.abc("RETURN0")]


class _Image:
    """A flat memory image of the synthetic game process."""

    def __init__(self) -> None:
        self.data = bytearray(IMAGE_SIZE)
        self.next = HEAP
        self.strings: dict[tuple[str, bool], int] = {}

    def put(self, addr: int, raw: bytes) -> None:
        offset = addr - BASE
        self.data[offset : offset + len(raw)] = raw

    def q(self, addr: int, value: int) -> None:
        self.put(addr, struct.pack("<Q", value))

    def alloc(self, size: int) -> int:
        addr = self.next
        self.next += (size + 15) // 16 * 16
        if self.next > BASE + IMAGE_SIZE:
            raise RuntimeError("synthetic heap is full")
        return addr

    def string(self, text: str, long: bool = False) -> tuple[int, int]:
        key = (text, long)
        if key not in self.strings:
            raw = text.encode()
            head = bytearray(24)
            head[8] = 0x54 if long else 0x44
            if long:
                struct.pack_into("<Q", head, 16, len(raw))
            else:
                head[11] = len(raw)
            addr = self.alloc(24 + len(raw) + 1)
            self.put(addr, bytes(head) + raw + b"\0")
            self.strings[key] = addr
        return self.strings[key], 0x54 if long else 0x44

    def value(self, item) -> tuple[int, int]:
        if isinstance(item, tuple):
            return (self.table_head(), 0x45) if item[0] == "table" else item
        if item is None or isinstance(item, bool):
            return 0, SIMPLE_TAGS[item]
        if isinstance(item, str):
            return self.string(item, long=len(item) > LONG_STRING)
        if isinstance(item, float):
            return struct.unpack("<Q", struct.pack("<d", item))[0], 0x13
        return item & (2**64 - 1), 0x03

    def table_head(self) -> int:
        return self.alloc(56)

    def fill_table(self, addr: int, nodes: list, lsize: int, array=()) -> None:
        values = [self.value(item) for item in array]
        array_addr = self.alloc(max(len(values), 1) * 16)
        for i, (data, tag) in enumerate(values):
            self.put(array_addr + i * 16, struct.pack("<Q", data) + bytes([tag]))
        node_addr = self.alloc((1 << lsize) * 24)
        for i, entry in enumerate(nodes):
            if entry is None:
                continue
            key, item = entry
            kdata, ktag = self.value(key)
            vdata, vtag = self.value(item)
            raw = bytearray(24)
            struct.pack_into("<Q", raw, 0, vdata)
            raw[8], raw[9] = vtag, ktag
            struct.pack_into("<Q", raw, 16, kdata)
            self.put(node_addr + i * 24, bytes(raw))
        head = bytearray(56)
        head[8], head[11] = 0x45, lsize
        struct.pack_into("<I", head, 12, len(values))
        struct.pack_into("<QQ", head, 16, array_addr if values else 0, node_addr)
        self.put(addr, bytes(head))

    def table(self, nodes: list, lsize: int, array=()) -> tuple[int, int]:
        addr = self.table_head()
        self.fill_table(addr, nodes, lsize, array)
        return addr, 0x45

    def closure(self, consts: list, code: list[int], stack=None) -> tuple[int, int]:
        values = [self.value(item) for item in consts]
        k_addr = self.alloc(max(len(values), 1) * 16)
        for i, (data, tag) in enumerate(values):
            self.put(k_addr + i * 16, struct.pack("<Q", data) + bytes([tag]))
        code_addr = self.alloc(len(code) * 4)
        self.put(code_addr, struct.pack(f"<{len(code)}I", *code))
        proto = self.alloc(128)
        head = bytearray(128)
        struct.pack_into("<ii", head, 20, len(values), len(code))
        struct.pack_into("<QQ", head, 56, k_addr, code_addr)
        if stack is not None:
            head[12:16] = bytes(stack)
        self.put(proto, bytes(head))
        closure = self.alloc(40)
        self.q(closure + 24, proto)
        self.data[closure - BASE + 8] = 0x46
        return closure, 0x46


def _bl(pc: int, target: int) -> int:
    return 0x94000000 | (((target - pc) // 4) & 0x3FFFFFF)


def _write_elf(img: _Image) -> None:
    head = bytearray(64)
    head[0:4] = b"\x7fELF"
    struct.pack_into("<Q", head, 32, 64)
    struct.pack_into("<HH", head, 54, 56, 2)
    img.put(BASE, bytes(head))
    load = struct.pack("<IIQQQQQQ", 1, 5, 0, 0, 0, 0x2000, 0x2000, 0x1000)
    dynamic = struct.pack("<IIQQQQQQ", 2, 6, 0x800, 0x800, 0x800, 80, 80, 8)
    img.put(BASE + 64, load + dynamic)
    names = b"\0igame_getLuaState\0lua_pushnil\0"
    strtab = 0xB00
    img.put(BASE + strtab, names)
    dyn = [(4, 0x900), (6, 0xA00), (5, BASE + strtab), (10, len(names)), (0, 0)]
    img.put(BASE + 0x800, b"".join(struct.pack("<QQ", t, v) for t, v in dyn))
    symbols = [
        (0, 0, 0),
        (1, 0, 0),
        (9999, 12, 0x1200),
        (19, 12, 0x1200),
        (1, 12, 0x1000),
    ]
    img.put(BASE + 0x900, struct.pack("<II", 1, len(symbols)))
    img.put(
        BASE + 0xA00,
        b"".join(
            struct.pack("<IBBHQQ", name, 0x12, 0, section, value, 16)
            for name, section, value in symbols
        ),
    )
    fn = BASE + 0x1000
    getter = BASE + 0x1100
    words = [
        0xA9BF7BFD,
        0x910003FD,
        _bl(fn + 8, BASE + 0xF00),
        _bl(fn + 12, getter),
        0xF9400000,
        0xA8C17BFD,
        0xD65F03C0,
    ]
    img.put(fn, struct.pack(f"<{len(words)}I", *words))
    page_delta = ((SLOT & ~0xFFF) - ((getter + 4) & ~0xFFF)) >> 12
    adrp = 0x90000000 | ((page_delta & 3) << 29) | ((page_delta >> 2) << 5) | 8
    ldr = 0xF9400000 | (((SLOT & 0xFFF) // 8) << 10) | (8 << 5)
    getter_words = [0xF9400000 | (9 << 5) | 1, adrp, 0xD503201F, ldr, 0xD65F03C0]
    img.put(getter, struct.pack(f"<{len(getter_words)}I", *getter_words))


def _write_state_chain(img: _Image) -> int:
    pointer = img.alloc(16)
    img.q(SLOT, pointer)
    engine = img.alloc(16)
    img.q(pointer, engine)
    middle = img.alloc(16)
    img.q(engine + 8, middle)
    state = img.alloc(48)
    img.q(middle + 8, state)
    img.data[state - BASE + 8] = 0x48
    global_state = img.alloc(80)
    img.q(state + 24, global_state)
    registry = img.table_head()
    img.q(global_state + 64, registry)
    return registry


def _class_tables(img: _Image, variant: str) -> dict:
    module = img.table_head()
    parent_a = img.table_head()
    parent_b = img.table_head()
    auto_consts = list(CONSTS_0_51 if variant == "v051" else CONSTS_0_52)
    if variant == "missing_const":
        auto_consts.remove("GetAutoPetList")
    code_size = 160 if variant == "v051" else 177
    auto_code = _original_code(code_size)
    if variant == "already_patched":
        patched = build_code([(24, 3, 3)], 1, 5, 21, 20)
        auto_code = patched + auto_code[len(patched) :]
    auto = img.closure(auto_consts, auto_code)
    dummy = img.closure(["print"], [bc.abc("RETURN0")])
    preset_consts = ["self", "tid", "pairs", "AddUnitToGrid", 3]
    if variant == "no_donor":
        preset_consts = ["self", "tid", "pairs"]
    preset = img.closure(preset_consts, [bc.abc("RETURN0")])
    gs_dict = img.closure(["tid", "pairs"], [bc.abc("RETURN0")])
    add_unit = img.closure(["AddUnitToGrid", "x"], [bc.abc("RETURN0")])
    if variant == "v051":
        module_nodes = [
            ("AutoLineup", auto),
            ("__index", (parent_b, 0x45)),
            None,
            ("__name", "Src.UI.Battle.View.StageBattlePrepareView.Class"),
        ]
        img.fill_table(module, module_nodes, 2, array=[5, "arr"])
        img.fill_table(
            parent_b,
            [("BuildAutoLineupGSDict", gs_dict), ("super", (parent_a, 0x45))],
            1,
        )
        img.fill_table(
            parent_a,
            [("AutoLineupAddUnit", add_unit), None, ("OnShow", dummy), None],
            2,
        )
    else:
        auto_name = "AutoLineupV2" if variant == "no_autolineup" else AUTO_LINEUP
        module_nodes = [
            ("__name", "Src.UI.Battle.View.StageBattlePrepareView.Class"),
            ("super", (parent_a, 0x45)),
            ("__index", (module, 0x45)),
            ("OnShow", dummy),
            (7, True),
            None,
            ("count", 2.5),
            None,
        ]
        img.fill_table(module, module_nodes, 3, array=[5, "arr", None])
        img.fill_table(
            parent_a,
            [
                (auto_name, auto),
                ("PresetLineup", preset),
                ("super1", (parent_b, 0x45)),
                ("GetAutoPetList", dummy),
            ],
            2,
        )
        b_nodes, b_size = [("super", (parent_a, 0x45)), None], 1
        if variant != "no_donor":
            b_nodes, b_size = (
                [
                    ("BuildAutoLineupGSDict", gs_dict),
                    ("AutoLineupAddUnit", add_unit),
                    ("super", (parent_a, 0x45)),
                    None,
                ],
                2,
            )
        img.fill_table(parent_b, b_nodes, b_size)
    return {
        "module": module,
        "auto": auto,
        "auto_consts": auto_consts,
        "code_size": code_size,
    }


def _proto_of(img: _Image, closure: tuple[int, int]) -> int:
    at = closure[0] - BASE + 24
    return int.from_bytes(img.data[at : at + 8], "little")


def _code_of(img: _Image, closure: tuple[int, int]) -> int:
    at = _proto_of(img, closure) - BASE + 64
    return int.from_bytes(img.data[at : at + 8], "little")


HOSTED_SIZES = {
    "v053": {
        "OnTouchEnded": 114,
        "InitUIRef": 129,
        "Show": 90,
        "FitPrepareCamera": 319,
        "SmallSetup": 60,
    },
    "v053_donor_host": {"InitUIRef": 129, "Show": 90},
    "v053_busy_only": {"OnTouchEnded": 114, "Show": 90, "SmallSetup": 60},
    "v053_no_host": {"InitUIRef": 60, "Show": 50},
    "v053_already_patched": {"InitUIRef": 129, "Show": 90},
}
HOSTED_AUTO_SIZE = 56
HOSTED_STACK = [1, 0, 5, 0]
HOST_STACK = [1, 0, 9, 0]
MODULE_NODES = 16


def _hosted_tables(img: _Image, variant: str) -> dict:
    module = img.table_head()
    parent_a = img.table_head()
    parent_b = img.table_head()
    auto = img.closure(
        list(CONSTS_0_52), _original_code(HOSTED_AUTO_SIZE), stack=HOSTED_STACK
    )
    functions = {
        name: img.closure([name, "self"], _original_code(size), stack=HOST_STACK)
        for name, size in HOSTED_SIZES[variant].items()
    }
    preset = img.closure(
        ["self", "tid", "pairs", "AddUnitToGrid", 3], [bc.abc("RETURN0")]
    )
    gs_size = 100 if variant == "v053_donor_host" else 1
    gs_dict = img.closure(["tid", "pairs"], _original_code(gs_size))
    add_unit = img.closure(["AddUnitToGrid", "x"], [bc.abc("RETURN0")])
    nodes = [
        ("__name", "Src.UI.Battle.View.StageBattlePrepareView.Class"),
        ("super", (parent_a, 0x45)),
        ("__index", (module, 0x45)),
        ("AutoLineup", auto),
        ("Native", (0x1234, 0x16)),
        (7, True),
        *functions.items(),
    ]
    img.fill_table(module, nodes + [None] * (MODULE_NODES - len(nodes)), 4, [5])
    img.fill_table(
        parent_a, [("PresetLineup", preset), ("super1", (parent_b, 0x45))], 1
    )
    img.fill_table(
        parent_b,
        [
            ("BuildAutoLineupGSDict", gs_dict),
            ("AutoLineupAddUnit", add_unit),
            ("super", (parent_a, 0x45)),
            None,
        ],
        2,
    )
    if variant == "v053_already_patched":
        host = _code_of(img, functions["InitUIRef"])
        patched = build_code([(24, 3, 3)], 1, 5, 21, 20)
        img.put(host, struct.pack(f"<{len(patched)}I", *patched))
        proto = _proto_of(img, auto)
        img.put(proto + 12, bytes([1, 0, 20, 0]))
        img.q(proto + 64, host)
    return {
        "module": module,
        "auto": auto,
        "auto_consts": CONSTS_0_52,
        "code_size": HOSTED_AUTO_SIZE,
        "hosts": {name: _code_of(img, f) for name, f in functions.items()},
    }


def build_image(variant: str) -> dict:
    """Build one synthetic process and return its image with what is where."""
    img = _Image()
    _write_elf(img)
    registry = _write_state_chain(img)
    if variant.startswith("v053"):
        classes = _hosted_tables(img, variant)
    else:
        classes = _class_tables(img, variant)
    module, auto = classes["module"], classes["auto"]
    loaded = img.table(
        [(MODULE, (module, 0x45)), ("string", img.table([], 0)), None, None], 2
    )
    package = img.table([("loaded", loaded), ("path", "./?.lua")], 1)
    version = "Lua 5.3" if variant == "lua53" else "Lua 5.4"
    globals_table = img.table(
        [
            ("_VERSION", version),
            None,
            ("package", package),
            ("print", (0x1234, 0x16)),
            (1, True),
            None,
            None,
            None,
        ],
        3,
    )
    img.fill_table(registry, [], 0, array=[(0, 0x45), globals_table])
    auto_proto = int.from_bytes(
        img.data[auto[0] - BASE + 24 : auto[0] - BASE + 32], "little"
    )
    code_addr = int.from_bytes(
        img.data[auto_proto - BASE + 64 : auto_proto - BASE + 72], "little"
    )
    k_addr = int.from_bytes(
        img.data[auto_proto - BASE + 56 : auto_proto - BASE + 64], "little"
    )
    out = {
        "variant": variant,
        "data": bytes(img.data),
        "auto_code": code_addr,
        "auto_code_size": classes["code_size"],
        "auto_k": k_addr,
        "auto_k_size": len(classes["auto_consts"]),
    }
    if "hosts" in classes:
        out["auto_proto"] = auto_proto
        out["hosts"] = classes["hosts"]
    return out


class _FakeGame:
    """The device shell of one synthetic game process (also run by the Rust tests)."""

    def __init__(self, image: dict, fake: dict) -> None:
        self.memory = bytearray(image["data"])
        self.pid = fake.get("pid", PID)
        self.su_ok = set(fake.get("su_ok", ["su -c"]))
        self.su_denied = fake.get("su_denied", BAD_SU)
        self.dumpsys = fake.get("dumpsys", "")
        self.listing = fake.get("listing", "")
        self.writable = fake.get("writable", True)
        self.readable = fake.get("readable", True)
        self.commands: list[str] = []

    def __call__(self, command: str) -> bytes:
        self.commands.append(command)
        return self.answer(command).encode()

    def answer(self, command: str) -> str:
        if command.startswith("pidof "):
            return f"{self.pid}\n" if self.pid else ""
        for form in SU_FORMS:
            prefix = f'{form} "'
            if command.startswith(prefix) and command.endswith('"'):
                if form not in self.su_ok:
                    return self.su_denied
                return self.root(command[len(prefix) : -1])
        return "/system/bin/sh: unknown command\n"

    def root(self, inner: str) -> str:
        if re.fullmatch(r"cat /proc/\d+/maps", inner):
            return MAPS + "\n"
        if inner == f"dumpsys package {PACKAGE} | grep versionName":
            return self.dumpsys
        if inner == f"ls /data/data/{PACKAGE}/files":
            return self.listing
        if "base64 -d" in inner:
            encoded, seek = re.search(r"echo (\S+) \|.*seek=(\d+)", inner).groups()
            data = base64.b64decode(encoded)
            start = int(seek) * 4 - BASE
            if self.writable and 0 <= start and start + len(data) <= len(self.memory):
                self.memory[start : start + len(data)] = data
            return ""
        if inner.startswith("echo @"):
            out = []
            for part in re.split(r"; (?=echo @)", inner):
                marker = re.match(r"echo @(\w+)", part).group(1)
                skip, count = (
                    int(x) for x in re.search(r"skip=(\d+) count=(\d+)", part).groups()
                )
                out.append(f"@{marker}")
                start = skip * 4096 - BASE
                if not self.readable or start < 0:
                    continue
                chunk = bytes(self.memory[start : start + count * 4096])
                out += [
                    " " + " ".join(f"{b:02x}" for b in chunk[i : i + 16])
                    for i in range(0, len(chunk), 16)
                ]
            return "\n".join(out) + "\n"
        return ""


class _LogCapture(logging.Handler):
    """Collects ``(level, message)`` of every log record."""

    def __init__(self) -> None:
        super().__init__(level=logging.DEBUG)
        self.records: list[list[str]] = []

    def emit(self, record: logging.LogRecord) -> None:
        message = record.getMessage()
        message = re.sub(r"\(\d+ giây\)", "(N giây)", message)
        message = re.sub(r" in \d+\.\d s,", " in N s,", message)
        self.records.append([record.levelname, message])


def _capture():
    handler = _LogCapture()
    root = logging.getLogger()
    root.addHandler(handler)
    previous = root.level
    root.setLevel(logging.DEBUG)

    def stop() -> None:
        root.removeHandler(handler)
        root.setLevel(previous)

    return handler, stop


def _unit(row: int, col: int, tatari_id: str) -> dict:
    return {"row": row, "col": col, "tatari_id": tatari_id}


BATTLE_UNITS = [_unit(1, 5, "water-12"), _unit(5, 1, "rock-4"), _unit(3, 3, "fire-9")]
ELEMENTS = ("water", "fire", "grass", "rock", "lightning")
FULL_UNITS = [
    _unit(1 + i // 5, 1 + i % 5, f"{ELEMENTS[i % 5]}-{1 + i // 5}") for i in range(16)
]
DOJO_UNITS = [
    _unit(1, 1, "grass-4"),
    _unit(1, 3, "grass-7"),
    _unit(2, 2, "grass-1"),
    _unit(4, 1, "grass-14"),
    _unit(4, 3, "grass-10"),
]


def _writes(commands: list[str]) -> list[dict]:
    out = []
    for command in commands:
        found = re.search(r"echo (\S+) \| base64 -d.*seek=(\d+)", command)
        if found:
            out.append(
                {
                    "addr": int(found.group(2)) * 4,
                    "hex": base64.b64decode(found.group(1)).hex(),
                }
            )
    return out


def _diff(before: bytes, after: bytes) -> list[dict]:
    out = []
    i = 0
    while i < len(before):
        if before[i] == after[i]:
            i += 1
            continue
        j = i
        while j < len(before) and before[j] != after[j]:
            j += 1
        out.append({"addr": BASE + i, "hex": after[i:j].hex()})
        i = j
    return out


def run_scenario(name: str, variant: str, fake: dict, steps: list[dict]) -> dict:
    """Run deploy steps against a fake game and record everything observable."""
    image = IMAGES[variant]
    game = _FakeGame(image, fake)
    state_dir = tempfile.TemporaryDirectory()
    use_state = any(step.get("new_deployer") for step in steps)
    deployer = None
    recorded_steps = []
    for step in steps:
        if step.get("pid"):
            game.pid = step["pid"]
        installed: list[dict] = []
        counter = step.get("counter")

        def press(installed=installed) -> None:
            code = image["auto_code"] - BASE
            k = image["auto_k"] - BASE
            snapshot = {
                "code": game.memory[code : code + image["auto_code_size"] * 4].hex(),
                "k": game.memory[k : k + image["auto_k_size"] * 16].hex(),
            }
            if "auto_proto" in image:
                proto = image["auto_proto"] - BASE
                header = bytes(game.memory[proto : proto + 128])
                running = int.from_bytes(header[64:72], "little") - BASE
                snapshot["proto"] = header.hex()
                snapshot["running"] = game.memory[
                    running : running + MAX_CODE * 4
                ].hex()
            installed.append(snapshot)

        if deployer is None or step.get("new_deployer"):
            deployer = QuickDeployer(
                game,
                press,
                read_deployed_count=None if counter == "absent" else (lambda: None),
                mapping=TatariMap(override_file=Path(state_dir.name, "none.json")),
                state_dir=Path(state_dir.name) if use_state else None,
                settle_seconds=0,
            )
        deployer._press = press
        if counter != "absent":
            deployer._read_count = lambda counter=counter: counter
        start = len(game.commands)
        handler, stop = _capture()
        entry: dict = {
            "units": step["units"],
            "layout": step.get("layout", "battle"),
            "counter": counter,
            "pid": game.pid,
            "new_deployer": bool(step.get("new_deployer")),
        }
        try:
            result = deployer.deploy(step["units"], layout=entry["layout"])
            entry["outcome"] = {
                "count": result.count,
                "needed": result.needed,
                "verified": result.verified,
                "complete": result.complete,
            }
            entry["error"] = None
        except Exception as error:
            entry["outcome"] = None
            entry["error"] = _error_json(error)
        finally:
            stop()
        entry["commands"] = game.commands[start:]
        entry["logs"] = handler.records
        entry["writes"] = _writes(entry["commands"])
        entry["installed"] = installed[0] if installed else None
        if use_state:
            state_file = Path(state_dir.name, "quick_formation_state.json")
            entry["state"] = (
                json.loads(state_file.read_text(encoding="utf-8"))
                if state_file.exists()
                else None
            )
        recorded_steps.append(entry)
    state_dir.cleanup()
    return {
        "id": name,
        "image": f"quick_formation/{variant}.bin",
        "fake": fake,
        "steps": recorded_steps,
        "final_diff": _diff(image["data"], bytes(game.memory)),
    }


VARIANTS = (
    "v052",
    "v051",
    "no_autolineup",
    "missing_const",
    "lua53",
    "no_donor",
    "already_patched",
    "v053",
    "v053_donor_host",
    "v053_busy_only",
    "v053_no_host",
    "v053_already_patched",
)
IMAGES = {variant: build_image(variant) for variant in VARIANTS}
CATALOG_0_52 = (
    "CombineLpakCatalog.afkarena_v0.51.1.171352.bin\n"
    "CombineLpakCatalog.afkarena_v0.52.1.179122.bin\nafk.bin\n"
)


def hosted_scenarios() -> list[dict]:
    """Deploy scenarios of the game 0.53.1, whose AutoLineup is too short."""
    v053 = {
        "dumpsys": "    versionName=0.52.1\n",
        "listing": "CombineLpakCatalog.afkarena_v0.53.1.188201.bin\n",
    }
    return [
        run_scenario(
            "hosted_0_53_1",
            "v053",
            v053,
            [
                {"units": BATTLE_UNITS, "counter": 3},
                {"units": FULL_UNITS, "counter": 15},
                {"units": DOJO_UNITS, "layout": "dojo", "counter": 5},
            ],
        ),
        run_scenario(
            "hosted_state_file_reused",
            "v053",
            v053,
            [
                {"units": BATTLE_UNITS, "counter": 3, "new_deployer": True},
                {"units": FULL_UNITS, "counter": 15, "new_deployer": True},
            ],
        ),
        run_scenario(
            "hosted_in_a_donor",
            "v053_donor_host",
            v053,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "hosted_in_a_busy_function",
            "v053_busy_only",
            v053,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "hosted_no_function_long_enough",
            "v053_no_host",
            v053,
            [
                {"units": BATTLE_UNITS, "counter": 3},
                {"units": BATTLE_UNITS, "counter": 3},
            ],
        ),
        run_scenario(
            "hosted_already_patched_without_state",
            "v053_already_patched",
            v053,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "hosted_write_does_not_stick",
            "v053",
            {**v053, "writable": False},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
    ]


def scenarios() -> list[dict]:
    """Every deploy scenario."""
    v052 = {"dumpsys": "    versionName=0.51.1\n", "listing": CATALOG_0_52}
    v060 = {
        "dumpsys": "    versionName=0.51.1\n",
        "listing": "CombineLpakCatalog.afkarena_v0.60.0.200000.bin\n",
    }
    return [
        run_scenario(
            "battle_0_52_through_parent",
            "v052",
            v052,
            [
                {"units": BATTLE_UNITS, "counter": 3},
                {"units": FULL_UNITS, "counter": 15},
            ],
        ),
        run_scenario(
            "dojo_0_51_apk_version",
            "v051",
            {"dumpsys": "versionName=0.51.1\n", "listing": "afk.bin\n"},
            [{"units": DOJO_UNITS, "layout": "dojo", "counter": 5}],
        ),
        run_scenario(
            "unverified_version_still_tried",
            "v052",
            v060,
            [
                {"units": BATTLE_UNITS, "counter": 2},
                {"units": BATTLE_UNITS, "counter": 3},
            ],
        ),
        run_scenario(
            "unsupported_build_then_restart",
            "no_autolineup",
            v060,
            [
                {"units": BATTLE_UNITS, "counter": 3},
                {"units": BATTLE_UNITS, "counter": 3},
                {"units": BATTLE_UNITS, "counter": 3, "pid": RESTARTED_PID},
            ],
        ),
        run_scenario(
            "missing_constant",
            "missing_const",
            v052,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario("lua_5_3", "lua53", v052, [{"units": BATTLE_UNITS, "counter": 3}]),
        run_scenario(
            "no_donor_constants",
            "no_donor",
            v052,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "already_patched_without_state",
            "already_patched",
            v052,
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "no_su",
            "v052",
            {**v052, "su_ok": [], "su_denied": NO_SU},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "su_fallback_syntax",
            "v052",
            {**v052, "su_ok": ["su 0 sh -c"]},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "game_not_running",
            "v052",
            {**v052, "pid": ""},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "unreadable_memory",
            "v052",
            {**v052, "readable": False},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "write_does_not_stick",
            "v052",
            {**v052, "writable": False},
            [{"units": BATTLE_UNITS, "counter": 3}],
        ),
        run_scenario(
            "counter_unreadable",
            "v052",
            v052,
            [
                {"units": BATTLE_UNITS, "counter": None},
                {"units": BATTLE_UNITS, "counter": "absent", "new_deployer": True},
            ],
        ),
        run_scenario(
            "state_file_reused",
            "v052",
            v052,
            [
                {"units": BATTLE_UNITS, "counter": 3, "new_deployer": True},
                {
                    "units": DOJO_UNITS,
                    "layout": "dojo",
                    "counter": 5,
                    "new_deployer": True,
                },
            ],
        ),
        run_scenario(
            "formation_errors",
            "v052",
            v052,
            [
                {"units": [_unit(1, 1, "fire-99")], "counter": 1},
                {"units": [_unit(1, 1, "rock-5"), _unit(1, 2, "rock-5")], "counter": 1},
                {"units": [_unit(5, 1, "rock-5")], "layout": "dojo", "counter": 1},
                {"units": [_unit(1, 4, "rock-5")], "layout": "dojo", "counter": 1},
                {"units": [_unit(1, 1, "rock-5")], "layout": "pvp", "counter": 1},
                {"units": [], "layout": "pvp", "counter": 0},
            ],
        ),
    ]


def _value_json(value):
    if isinstance(value, dict):
        return {"type": value["type"], "tag": value["tag"], "address": value["address"]}
    return value


def _table_json(table: dict) -> list:
    return [[key, _value_json(value)] for key, value in table.items()]


def _proto_json(proto: Proto, words: list[int]) -> dict:
    return {
        "address": proto.address,
        "code_address": proto.code_address,
        "code_size": proto.code_size,
        "k_address": proto.k_address,
        "k_size": proto.k_size,
        "consts": list(proto.consts),
        "max_stack": proto.max_stack,
        "code": words,
        "disassembly": bc.disassemble(words, proto.consts),
    }


def _host_json(host: Proto) -> dict:
    return {
        "address": host.address,
        "code_address": host.code_address,
        "code_size": host.code_size,
    }


def structure_cases() -> list[dict]:
    """What the Lua reader finds in every synthetic process."""
    cases = []
    for variant in VARIANTS:
        game = _FakeGame(IMAGES[variant], {})
        mem = DeviceMemory(game)
        mem.attach()
        base = mem.module_base("libigame.so")
        case = {
            "id": variant,
            "image": f"quick_formation/{variant}.bin",
            "module_base": base,
            "export": _exported_address(mem, base, "igame_getLuaState"),
            "lua_state": locate_lua_state(mem),
        }
        try:
            lua = LuaState(mem)
        except QuickDeployError as error:
            case["error"] = _error_json(error)
            cases.append(case)
            continue
        case["globals"] = lua.globals_addr
        case["globals_table"] = _table_json(lua.table(lua.globals_addr, arrays=False))
        module = lua.module(MODULE)
        case["module"] = _table_json(module)
        case["find_function"] = {
            name: _value_json(lua.find_function(module, name))
            for name in (
                AUTO_LINEUP,
                "PresetLineup",
                "BuildAutoLineupGSDict",
                "AutoLineupAddUnit",
                "GetAutoPetList",
                "OnShow",
                "Nope",
            )
        }
        function = lua.find_function(module, AUTO_LINEUP)
        if function is not None:
            proto = lua.closure_proto(function["address"])
            case["auto_lineup"] = _proto_json(proto, lua.code(proto))
            case["looks_patched"] = looks_patched(lua.code(proto))
            patcher = FormationPatcher(mem)
            host = None
            if proto.code_size < max_code_size():
                host = patcher._find_host(lua, module, proto)
                case["host"] = None if host is None else _host_json(host)
            try:
                plan = make_plan(proto, host)
                case["plan"] = [plan.k_clear, plan.k_pets, plan.slot_tid, plan.slot_add]
                if plan.hosted:
                    case["plan"] += [plan.host_code, plan.host_size]
            except UnsupportedBuild as error:
                case["plan"] = _error_json(error)
            try:
                donors = patcher._find_donors(lua, module)
                case["donors"] = {k: v.hex() for k, v in sorted(donors.items())}
            except UnsupportedBuild as error:
                case["donors"] = _error_json(error)
        case["commands"] = len(game.commands)
        cases.append(case)
    return cases


def _plan_proto(consts: list, code_size: int = 177) -> Proto:
    return Proto(1, 2, code_size, 3, len(consts), tuple(consts))


def hosted_plan_cases() -> list[dict]:
    """``make_plan`` with a host function, as the Python tests check it."""
    auto = Proto(1, 2, 56, 3, len(CONSTS_0_52), tuple(CONSTS_0_52))
    cases = []
    for name, proto, host in (
        ("short_with_long_host", auto, Proto(9, 10, 120, 11, 1, ("x",))),
        ("long_keeps_its_code", _plan_proto(CONSTS_0_52), Proto(9, 10, 500, 11, 1, ())),
        ("short_without_host", auto, None),
        ("short_host", auto, Proto(9, 10, 60, 11, 1, ("x",))),
        ("host_is_itself", auto, auto),
        ("host_exactly_long_enough", auto, Proto(9, 10, 87, 11, 1, ("x",))),
    ):
        try:
            plan = make_plan(proto, host)
            output = [
                plan.k_clear,
                plan.k_pets,
                plan.slot_tid,
                plan.slot_add,
                plan.host_code,
                plan.host_size,
                plan.hosted,
            ]
            error = None
        except UnsupportedBuild as caught:
            output = None
            error = _error_json(caught)
        cases.append(
            {
                "id": name,
                "auto": _host_json(proto),
                "host": None if host is None else _host_json(host),
                "output": output,
                "error": error,
            }
        )
    return cases


def pure_cases() -> dict:
    """Pure functions: cells, code, plans, versions, mapping."""
    cell_cases = []
    for layout in ("battle", "dojo", "pvp"):
        for row in range(0, 7):
            for col in range(0, 7):
                try:
                    output = list(cell_for(row, col, layout))
                    error = None
                except (ValueError, QuickDeployError) as caught:
                    output = None
                    error = _error_json(caught)
                cell_cases.append(
                    {
                        "layout": layout,
                        "row": row,
                        "col": col,
                        "output": output,
                        "error": error,
                    }
                )
    code_cases = []
    for cells, plan in (
        ([], (1, 5, 15, 16)),
        ([(24, 3, 5), (12, 1, 1), (7, 5, 2)], (1, 5, 15, 16)),
        ([(i + 1, 1 + i % 5, 1 + i // 5) for i in range(15)], (1, 5, 21, 20)),
        ([(255, 4, 1), (1, 2, 4)], (4, 2, 6, 5)),
    ):
        words = build_code(cells, *plan)
        code_cases.append(
            {
                "cells": [list(c) for c in cells],
                "plan": list(plan),
                "words": words,
                "disassembly": bc.disassemble(words),
                "looks_patched": looks_patched(words),
            }
        )
    tid_errors = []
    for tid in (0, 256, 300, -1):
        try:
            build_code([(tid, 1, 1)])
        except ValueError as error:
            tid_errors.append({"tid": tid, "error": _error_json(error)})
    plans = []
    for name, consts, size in (
        ("game_0_52", CONSTS_0_52, 177),
        (
            "by_name",
            ["a", "b", "GetAutoPetList", "c", "OnClickClearAllUnit", "d", "e"],
            177,
        ),
        ("missing_pets", [c for c in CONSTS_0_52 if c != "GetAutoPetList"], 177),
        ("missing_both", ["a", "b", "c"], 177),
        ("too_few", [None, "OnClickClearAllUnit", "GetAutoPetList", "x"], 177),
        ("too_short", CONSTS_0_52, 50),
        ("exactly_long_enough", CONSTS_0_52, 87),
        ("clear_last", ["GetAutoPetList", "a", "b", "OnClickClearAllUnit"], 177),
    ):
        try:
            plan = make_plan(_plan_proto(list(consts), size))
            output = [plan.k_clear, plan.k_pets, plan.slot_tid, plan.slot_add]
            error = None
        except UnsupportedBuild as caught:
            output = None
            error = _error_json(caught)
        plans.append(
            {
                "id": name,
                "consts": list(consts),
                "code_size": size,
                "output": output,
                "error": error,
            }
        )
    patched_checks = [
        {"words": words, "output": looks_patched(words)}
        for words in (
            [],
            [bc.abc("SELF", 4, 0, 1, 1)],
            build_code([(5, 1, 1)]),
            [bc.abc("EQK", 1, 0, 0, 1), bc.sj("JMP", 1), 0],
            [bc.abc("SELF", 4, 0, 1, 1), bc.abc("CALL", 4, 2, 1), bc.abc("SELF", 2)],
        )
    ]
    apk = [
        {"input": text, "output": parse_apk_version(text)}
        for text in (
            "    versionName=0.51.1\n",
            "nothing",
            "versionName=\n    versionName=0.52.1 extra",
            "versionCode=1 versionName=1.2.3-beta\n",
            "",
        )
    ]
    listings = [
        {"input": text, "output": parse_resource_version(text)}
        for text in (
            CATALOG_0_52,
            "afk.bin",
            "CombineLpakCatalog.afkarena_v0.52.1.9.bin\n"
            "CombineLpakCatalog.afkarena_v0.52.1.10.bin\n",
            "CombineLpakCatalog.afkarena_v0.9.0.5.bin "
            "CombineLpakCatalog.x_v0.10.0.1.bin",
            "CombineLpakCatalog.a_b_v1.2.3.4.bin",
            "CombineLpakCatalog.afkarena_v1.bin",
            "CombineLpakCatalog.afkarena_v1.2.bin",
            "CombineLpakCatalog.afkarena_v0.52.1.179122.binx",
            "CombineLpakCatalog.afkarena_v0.52.1.x.bin",
            "CombineLpakCatalog._v1.2.bin",
            "",
        )
    ]
    versions = []
    for apk_name, resource, build in (
        ("0.51.1", "0.52.1", "179122"),
        ("0.51.1", None, None),
        (None, "0.52.1", "1"),
        ("0.53.0", None, None),
        (None, None, None),
        ("0.52.1", "0.52.1", "179122"),
    ):
        version = GameVersion(apk_name, resource, build)
        versions.append(
            {
                "apk": apk_name,
                "resource": resource,
                "build": build,
                "name": version.name,
                "verified": version.verified,
                "describe": version.describe(),
            }
        )
    with tempfile.TemporaryDirectory() as tmp:
        mapping = TatariMap(override_file=Path(tmp, "o.json"))
        items = mapping.items()
        lookups = []
        for key in ("rock-5", "fire-9", "water-12", "fire-99", "rock-0", ""):
            try:
                lookups.append(
                    {"input": key, "output": mapping.tid(key), "error": None}
                )
            except QuickDeployError as error:
                lookups.append(
                    {"input": key, "output": None, "error": _error_json(error)}
                )
        mapping.set_override("fire-9", 99)
        override_text = Path(tmp, "o.json").read_text(encoding="utf-8")
    rank = build_rank_mapping({30: 2, 5: 3, 1: 2, 7: 6, 2: 5, 9: 4})
    return {
        "cell_for": cell_cases,
        "build_code": code_cases,
        "build_code_errors": tid_errors,
        "make_plan": plans,
        "make_plan_hosted": hosted_plan_cases(),
        "max_code_size": max_code_size(),
        "looks_patched": patched_checks,
        "apk_version": apk,
        "resource_version": [
            {"input": c["input"], "output": list(c["output"]) if c["output"] else None}
            for c in listings
        ],
        "game_version": versions,
        "verified_versions": list(VERIFIED_VERSIONS),
        "mapping": {
            "items": items,
            "lookups": lookups,
            "override_text": override_text,
            "rank": rank,
        },
    }


class _Bot(deploy.DeployMixin):
    """The deploy mixin without a device, to call ``_deploy_formation``."""

    device = None
    settings = None


def notice_cases() -> list[dict]:
    """What ``_deploy_formation`` logs when Quick deploy cannot be used."""
    bot = object.__new__(_Bot)
    bot._layout = BATTLE_LAYOUT
    deployer = MagicMock()
    bot._get_quick_deployer = MagicMock(return_value=deployer)
    bot._deploy_formation_by_drag = MagicMock(return_value=deploy.DeployResult(1, 1))
    unit = FormationUnit(
        row=1,
        col=1,
        tatari_id="rock-5",
        evolution_id="rock-5-1",
        tier=1,
        glitter=False,
        name="Punchimp",
    )
    formation = Formation(StageId(15, 50), (unit,))
    events = [
        ("unsupported", UnsupportedBuild("game phiên bản 0.60.0 chưa được hỗ trợ")),
        ("unsupported", UnsupportedBuild("again")),
        ("root", RootUnavailable("su: not found")),
        ("root", RootUnavailable("su: not found")),
        ("other", QuickDeployError("a species appears twice in the formation")),
        ("unverified", DeployResult(0, 1, verified=False)),
    ]
    cases = []
    for kind, outcome in events:
        if isinstance(outcome, Exception):
            deployer.deploy.side_effect = outcome
            message = str(outcome)
        else:
            deployer.deploy.side_effect = None
            deployer.deploy.return_value = outcome
            message = None
        handler, stop = _capture()
        try:
            bot._deploy_formation(formation)
        finally:
            stop()
        cases.append({"kind": kind, "message": message, "logs": handler.records})
    return cases


def main() -> None:
    """Write ``data/quick_formation.json`` and the memory images."""
    FIXTURES.mkdir(parents=True, exist_ok=True)
    for variant, image in IMAGES.items():
        (FIXTURES / f"{variant}.bin").write_bytes(image["data"])
    out = {
        "base": BASE,
        "maps": MAPS,
        "package": PACKAGE,
        "pid": PID,
        "su_forms": list(SU_FORMS),
        "su_denied_default": BAD_SU,
        "image_size": IMAGE_SIZE,
        "images": {
            variant: {
                key: value
                for key, value in image.items()
                if key not in ("data", "variant")
            }
            for variant, image in IMAGES.items()
        },
        "structures": structure_cases(),
        "scenarios": scenarios(),
        "hosted_scenarios": hosted_scenarios(),
        "pure": pure_cases(),
        "notices": notice_cases(),
    }
    (DATA / "quick_formation.json").write_text(
        json.dumps(out, indent=1, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    print({"scenarios": len(out["scenarios"]), "structures": len(out["structures"])})


if __name__ == "__main__":
    main()
