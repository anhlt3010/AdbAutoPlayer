"""Install a formation into the game by rewriting one Lua function in RAM.

What it does
------------
The battle preparation screen (``Src.UI.Battle.View.StageBattlePrepareView``) has a
Quick Deploy handler, ``AutoLineup``. While a formation is installed that function
(only its bytecode in the game's memory, no game file is touched) becomes::

    self:OnClickClearAllUnit()
    pets = self:GetAutoPetList()
    for each pet in pets whose species (``pet.tid``) is in the formation:
        self:AddUnitToGrid(pet, x[tid], y[tid], true, false)

so pressing the game's own "Triển Khai Nhanh" button puts every unit on its cell at
once. ``AddUnitToGrid`` is the call the game itself makes for each unit of its auto
lineup. Nothing is injected into the process and no debugger is attached.

Nothing about a game build is hard coded except names: the function is found by name
(also in the parent classes, where the game moves methods when it updates), and the
constants the new code needs (``OnClickClearAllUnit``, ``GetAutoPetList``, ``tid``,
``AddUnitToGrid``) are looked up by name in the function's constant table and in a few
other functions of the same screen. If one is missing the build is refused and nothing
is written.

The change lives in RAM only: a game restart removes it, and ``restore()`` puts the
original bytecode back (the deployer does that right after each deploy so the real
Quick Deploy button keeps working normally).
"""

from __future__ import annotations

import json
import logging
import struct
import time
from dataclasses import dataclass
from pathlib import Path

from . import luabc as bc
from .errors import UnsupportedBuild
from .luastate import LuaMemory, LuaState, Proto
from .memory import DeviceMemory

MODULE = "Src.UI.Battle.View.StageBattlePrepareView"
MAX_CELLS = 15
AUTO_LINEUP = "AutoLineup"
_CLEAR, _PETS = "OnClickClearAllUnit", "GetAutoPetList"
_TID, _ADD = "tid", "AddUnitToGrid"
# Functions whose constants hold the strings ``tid`` and ``AddUnitToGrid``. The first
# one has both in the game 0.52.1; the others have them in the game 0.51.1.
_DONORS = ("PresetLineup", "BuildAutoLineupGSDict", "AutoLineupAddUnit")
_TVALUE = 16  # size of one constant (a Lua TValue) in bytes
# Defaults of the constant indices of the game 0.51.1 (used by the unit tests).
_K_CLEAR, _K_PETS, _K_TID, _K_ADD = 1, 5, 15, 16


def build_code(
    cells: list[tuple[int, int, int]],
    k_clear: int = _K_CLEAR,
    k_pets: int = _K_PETS,
    k_tid: int = _K_TID,
    k_add: int = _K_ADD,
) -> list[int]:
    """Bytecode of the replacement ``AutoLineup``.

    Args:
        cells: ``(tid, x, y)`` per unit; ``tid`` is the game species id (1..255), ``x`` the
            column and ``y`` the row of the game's grid.
        k_clear: Constant index of ``OnClickClearAllUnit``.
        k_pets: Constant index of ``GetAutoPetList``.
        k_tid: Constant index that holds ``tid`` (written by ``install``).
        k_add: Constant index that holds ``AddUnitToGrid`` (written by ``install``).

    Returns:
        The instruction words.
    """
    code = [
        bc.abc("SELF", 4, 0, k_clear, 1),
        bc.abc("CALL", 4, 2, 1),  # self:OnClickClearAllUnit()
        bc.abc("SELF", 1, 0, k_pets, 1),
        bc.abc("CALL", 1, 2, 2),  # R1 = self:GetAutoPetList()
        bc.abc("NEWTABLE", 2),
        bc.op("EXTRAARG"),  # R2 = {}  (x by tid)
        bc.abc("NEWTABLE", 3),
        bc.op("EXTRAARG"),  # R3 = {}  (y by tid)
    ]
    for tid, x, y in cells:
        if not 1 <= tid <= 255:
            raise ValueError(f"tid {tid} does not fit a SETI immediate")
        code += [
            bc.asbx("LOADI", 4, x),
            bc.abc("SETI", 2, tid, 4),
            bc.asbx("LOADI", 4, y),
            bc.abc("SETI", 3, tid, 4),
        ]
    loop = len(code)
    code += [
        bc.asbx("LOADI", 5, 1),
        bc.abc("LEN", 6, 1),
        bc.asbx("LOADI", 7, 1),
        0,
    ]  # 0: FORPREP
    body = len(code)
    code += [
        bc.abc("GETTABLE", 9, 1, 8),
        bc.abc("GETFIELD", 10, 9, k_tid),  # pet, pet.tid
        bc.abc("GETTABLE", 11, 2, 10),  # x[tid]
        bc.abc("TEST", 11, 0, 0, 0),
        0,  # 0: JMP past the call
        bc.abc("GETFIELD", 12, 0, k_add),
        bc.abc("MOVE", 13, 0),
        bc.abc("MOVE", 14, 9),
        bc.abc("MOVE", 15, 11),
        bc.abc("GETTABLE", 16, 3, 10),
        bc.abc("LOADTRUE", 17),
        bc.abc("LOADFALSE", 18),
        bc.abc("CALL", 12, 7, 1),  # AddUnitToGrid
    ]
    jmp = body + 4
    end = len(code)
    code += [0, bc.abc("RETURN0")]  # 0: FORLOOP
    code[loop + 3] = bc.abx("FORPREP", 5, end - (loop + 3) - 1)
    code[jmp] = bc.sj("JMP", end - (jmp + 1))
    code[end] = bc.abx("FORLOOP", 5, end + 1 - body)
    return code


def looks_patched(words: list[int]) -> bool:
    """True when the first instructions are those of ``build_code`` (not the original)."""
    return (
        len(words) >= 3
        and words[0] & 127 == bc.op("SELF")
        and (words[0] >> 7) & 255 == 4
        and words[1] & 127 == bc.op("CALL")
        and (words[1] >> 7) & 255 == 4
        and words[2] & 127 == bc.op("SELF")
        and (words[2] >> 7) & 255 == 1
    )


@dataclass(frozen=True)
class Plan:
    """Which constants of ``AutoLineup`` the replacement code uses.

    Attributes:
        k_clear: Index of ``OnClickClearAllUnit`` (already in the function).
        k_pets: Index of ``GetAutoPetList`` (already in the function).
        slot_tid: Index of a constant the replacement overwrites with ``tid``.
        slot_add: Index of a constant the replacement overwrites with ``AddUnitToGrid``.
    """

    k_clear: int
    k_pets: int
    slot_tid: int
    slot_add: int

    @property
    def slots(self) -> tuple[int, int]:
        """The two overwritten constant slots."""
        return self.slot_tid, self.slot_add


def make_plan(auto: Proto) -> Plan:
    """Decide how to patch an ``AutoLineup`` prototype.

    Args:
        auto: The prototype found in the game.

    Returns:
        The constant indices to use.

    Raises:
        UnsupportedBuild: The function lacks something the replacement needs.
    """
    missing = [name for name in (_CLEAR, _PETS) if name not in auto.consts]
    if missing:
        raise UnsupportedBuild(
            f"AutoLineup của game không còn gọi {', '.join(missing)}"
        )
    k_clear, k_pets = auto.consts.index(_CLEAR), auto.consts.index(_PETS)
    free = [i for i in range(auto.k_size - 1, 0, -1) if i not in (k_clear, k_pets)]
    if len(free) < 2:
        raise UnsupportedBuild("AutoLineup của game có quá ít hằng số")
    needed = len(build_code([(i + 1, 1, 1) for i in range(MAX_CELLS)]))
    if auto.code_size < needed:
        raise UnsupportedBuild(
            f"AutoLineup của game quá ngắn ({auto.code_size} < {needed} lệnh)"
        )
    return Plan(k_clear, k_pets, free[0], free[1])


class FormationPatcher:
    """Finds ``AutoLineup`` in the running game and swaps its code.

    The addresses it finds (and the original code) are kept per game process, in memory
    and, when ``state_dir`` is given, in a small json file so that a new Python process
    can skip the slow search while the same game process is still running.
    """

    def __init__(self, mem: DeviceMemory, state_dir: Path | None = None) -> None:
        self.mem = mem
        self._state_file = (
            Path(state_dir, "quick_formation_state.json") if state_dir else None
        )
        self._lm = LuaMemory(mem)
        self._pid = 0
        self._auto: Proto | None = None
        self._plan: Plan | None = None
        self._donors: dict[str, bytes] = {}
        self._pristine: dict | None = None

    # -- state file --------------------------------------------------------------
    def _load_state(self) -> dict:
        if self._state_file and self._state_file.exists():
            try:
                state = json.loads(self._state_file.read_text(encoding="utf-8"))
                if state.get("pid") == self._pid:
                    return state
            except (OSError, ValueError):
                pass
        return {"pid": self._pid}

    def _save_state(self, state: dict) -> None:
        if self._state_file:
            self._state_file.write_text(json.dumps(state), encoding="utf-8")

    # -- resolving ---------------------------------------------------------------
    def _donors_ok(self, donors: dict[str, bytes]) -> bool:
        """Check that saved constant values still decode to ``tid`` / ``AddUnitToGrid``."""
        for name, tvalue in donors.items():
            if len(tvalue) != _TVALUE:
                return False
            data = struct.unpack_from("<Q", tvalue, 0)[0]
            if self._lm.value(data, tvalue[8]) != name:
                return False
        return set(donors) == {_TID, _ADD}

    def _reuse(self, state: dict) -> bool:
        """Try the addresses remembered for this game process."""
        try:
            auto = self._lm.proto_at(state["auto"])
            plan = make_plan(auto)
            donors = {n: bytes.fromhex(h) for n, h in state["donors"].items()}
            if not self._donors_ok(donors):
                return False
        except (KeyError, RuntimeError, ValueError, struct.error, UnsupportedBuild):
            return False
        self._auto, self._plan, self._donors = auto, plan, donors
        logging.info("Quick deploy: dùng lại vị trí hàm xếp đội hình đã nhớ.")
        return True

    def _find_donors(self, lua: LuaState, module: dict) -> dict[str, bytes]:
        """Find a constant holding ``tid`` and one holding ``AddUnitToGrid``."""
        wanted = {_TID, _ADD}
        found: dict[str, bytes] = {}
        for name in _DONORS:
            function = lua.find_function(module, name)
            if function is None:
                continue
            proto = lua.closure_proto(function["address"])
            for const in wanted - set(found):
                if const in proto.consts:
                    index = proto.consts.index(const)
                    found[const] = self.mem.read(
                        proto.k_address + index * _TVALUE, _TVALUE
                    )
            if set(found) == wanted:
                return found
        missing = ", ".join(sorted(wanted - set(found)))
        raise UnsupportedBuild(
            f"không tìm thấy hằng số {missing} trong màn xếp đội hình"
        )

    def _search(self, state: dict) -> None:
        """Find AutoLineup and the donor constants in the game's memory (slow)."""
        logging.info(
            "Quick deploy: đang tìm hàm xếp đội hình trong bộ nhớ game "
            "(lần đầu sau khi mở game mất khoảng 30 giây, bot vẫn đang chạy)..."
        )
        started = time.monotonic()
        lua = LuaState(self.mem)
        module = lua.module(MODULE)
        function = lua.find_function(module, AUTO_LINEUP)
        if function is None:
            raise UnsupportedBuild("game không còn hàm AutoLineup ở màn xếp đội hình")
        auto = lua.closure_proto(function["address"])
        plan = make_plan(auto)
        donors = self._find_donors(lua, module)
        self._auto, self._plan, self._donors = auto, plan, donors
        state["auto"] = auto.address
        state["donors"] = {name: tvalue.hex() for name, tvalue in donors.items()}
        logging.info(
            f"Quick deploy: đã tìm thấy hàm xếp đội hình "
            f"({time.monotonic() - started:.0f} giây)."
        )

    def _resolve(self) -> None:
        pid = self.mem.attach()
        if self._auto is not None and pid == self._pid:
            return
        self._pid, self._auto, self._plan, self._donors = pid, None, None, {}
        state = self._load_state()
        if not (state.get("auto") and state.get("donors") and self._reuse(state)):
            self._search(state)
        assert self._auto
        assert self._plan
        words = self._lm.code(self._auto)
        if not looks_patched(words):  # the function still has its original code
            state["pristine"] = {
                "code": struct.pack(f"<{len(words)}I", *words).hex(),
                "k": {
                    str(slot): self.mem.read(
                        self._auto.k_address + slot * _TVALUE, _TVALUE
                    ).hex()
                    for slot in self._plan.slots
                },
            }
        self._pristine = state.get("pristine")
        self._save_state(state)

    # -- public API ----------------------------------------------------------------
    def resolve(self) -> None:
        """Find ``AutoLineup`` without changing the game (raises when it cannot)."""
        self._resolve()

    def install(self, cells: list[tuple[int, int, int]]) -> int:
        """Rewrite ``AutoLineup`` for these ``(tid, x, y)`` cells; returns the code size."""
        if len(cells) > MAX_CELLS:
            raise ValueError(f"at most {MAX_CELLS} cells")
        self._resolve()
        assert self._auto
        assert self._plan
        plan, auto = self._plan, self._auto
        words = build_code(cells, plan.k_clear, plan.k_pets, *plan.slots)
        if len(words) > auto.code_size:
            raise UnsupportedBuild("the formation does not fit in AutoLineup")
        self.mem.write(auto.k_address + plan.slot_tid * _TVALUE, self._donors[_TID])
        self.mem.write(auto.k_address + plan.slot_add * _TVALUE, self._donors[_ADD])
        self.mem.write(auto.code_address, struct.pack(f"<{len(words)}I", *words))
        return len(words)

    def restore(self) -> bool:
        """Put the original ``AutoLineup`` back; False if no original was recorded."""
        self._resolve()
        assert self._auto
        if not self._pristine or not isinstance(self._pristine.get("k"), dict):
            return False
        auto = self._auto
        self.mem.write(auto.code_address, bytes.fromhex(self._pristine["code"]))
        for slot, tvalue in self._pristine["k"].items():
            self.mem.write(auto.k_address + int(slot) * _TVALUE, bytes.fromhex(tvalue))
        return True

    def is_original(self) -> bool:
        """True when ``AutoLineup`` currently has its original code."""
        self._resolve()
        assert self._auto
        return not looks_patched(self._lm.code(self._auto))
