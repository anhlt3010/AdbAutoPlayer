"""Clash of Critters: read the stage and the formation of the preparation screen.

Both live in the Lua heap of the running game (see the memory note
``lineup-ram-findings``): the unit list of ``StageBattleController`` and the stage id
of ``StageController.stageModel``. Reading only reads memory: no tap, no patch, no
input to the game. The lineup is turned into the shape the formations server stores
(``row``/``col``/``evolution_id``).
"""

import logging
import re
from collections.abc import Callable
from dataclasses import dataclass
from typing import Literal

from adb_auto_player.device.adb import AdbController
from adb_auto_player.games.clash_of_critters.formation_view import (
    _PACKAGE_NAME_PREFIXES,
    ViewUnit,
    sprite_data_uri,
)
from adb_auto_player.games.clash_of_critters.quick_formation.errors import (
    GameNotRunning,
    RootUnavailable,
    UnsupportedBuild,
)
from adb_auto_player.games.clash_of_critters.quick_formation.luastate import LuaState
from adb_auto_player.games.clash_of_critters.quick_formation.mapping import TatariMap
from adb_auto_player.games.clash_of_critters.quick_formation.memory import (
    DeviceMemory,
)
from adb_auto_player.games.clash_of_critters.tatari_api import TatariApi, get_api
from adb_auto_player.games.clash_of_critters.tatari_db import TatariDb
from pydantic import BaseModel

RamFormationStatus = Literal[
    "ok",
    "no_device",
    "no_root",
    "game_not_running",
    "not_on_preparation",
    "empty_field",
    "unmapped_unit",
    "unsupported_stage",
    "unsupported",
    "error",
]

_PREPARE_VIEW = "BattlePrepare"
_OWN_CAMP = 1
_FIELD_SIZE = 5
_LUA_TABLE = 5
_STAGE_LABEL = re.compile(r"\d+-\d+")
# Columns (1-based) of a ``config.StageTable`` row (header: StageHeaderTable).
_STAGE_LABEL_COLUMN = 4
_STAGE_BOSS_COLUMN = 6


@dataclass(frozen=True)
class RawUnit:
    """One unit of the field as the game holds it."""

    camp: int
    tid: int
    evo_tid: int
    shiny: bool
    level: int
    grid_x: int
    grid_y: int


@dataclass(frozen=True)
class RawLineup:
    """What the Lua heap says about the preparation screen."""

    view_type: str | None
    stage_id: int | None
    stage_label: str | None
    is_boss: bool
    deploy_limit: int | None
    units: list[RawUnit]
    # Entries of the unit list that belong to another camp (the enemy, which has no
    # pet data), and entries of ours that could not be decoded.
    foreign_units: int = 0
    undecoded_units: int = 0


class RamFormationResponse(BaseModel):
    """Answer of the RAM read command."""

    status: RamFormationStatus
    message: str | None = None
    stage: str | None = None
    stage_id: int | None = None
    is_boss: bool = False
    level: int | None = None
    deploy_limit: int | None = None
    units: list[ViewUnit] = []
    sprites: dict[str, str] = {}


class _NoDeviceError(Exception):
    """No ADB device could be opened."""


def _child(lua: LuaState, parent: dict | None, key: object) -> dict | None:
    """Decode the table a field of ``parent`` refers to, or None."""
    if parent is None:
        return None
    ref = parent.get(key)
    if not isinstance(ref, dict) or ref.get("type") != _LUA_TABLE:
        return None
    try:
        return lua.table(ref["address"])
    except (RuntimeError, ValueError):
        return None


def _int(value: object) -> int | None:
    if isinstance(value, bool) or not isinstance(value, int | float):
        return None
    return int(value)


_OWN = "own"
_FOREIGN = "foreign"
_UNDECODED = "undecoded"


def _raw_unit(lua: LuaState, ref: object) -> tuple[RawUnit | None, str]:
    """Decode one entry of the unit list.

    Returns:
        The unit and ``"own"``; or None with ``"foreign"`` (another camp, decided
        from its ``camp`` alone) or ``"undecoded"`` (a field could not be read).
    """
    if not isinstance(ref, dict) or ref.get("type") != _LUA_TABLE:
        return None, _UNDECODED
    try:
        unit = lua.table(ref["address"])
    except (RuntimeError, ValueError):
        return None, _UNDECODED
    camp = _int(unit.get("camp"))
    if camp is not None and camp != _OWN_CAMP:
        return None, _FOREIGN
    pet = _child(lua, unit, "petData")
    ai = _child(lua, unit, "ai")
    fields = (
        camp,
        _int(unit.get("tid")),
        _int(pet.get("evoTID")) if pet else None,
        _int(unit.get("level")),
        _int(ai.get("gridX")) if ai else None,
        _int(ai.get("gridY")) if ai else None,
    )
    if pet is None or any(value is None for value in fields):
        return None, _UNDECODED
    camp, tid, evo_tid, level, grid_x, grid_y = fields
    return (
        RawUnit(
            camp=camp,  # type: ignore[arg-type]
            tid=tid,  # type: ignore[arg-type]
            evo_tid=evo_tid,  # type: ignore[arg-type]
            shiny=pet.get("showShiny") is True,
            level=level,  # type: ignore[arg-type]
            grid_x=grid_x,  # type: ignore[arg-type]
            grid_y=grid_y,  # type: ignore[arg-type]
        ),
        _OWN,
    )


def read_raw_lineup(lua: LuaState) -> RawLineup:
    """Walk the Lua heap down to the stage and the field units.

    Args:
        lua: The decoder of the running game's Lua state.

    Returns:
        What was found. A path that is missing gives ``view_type=None`` or an empty
        unit list, never an exception; the units are only read on the preparation
        screen.
    """
    empty = RawLineup(None, None, None, False, None, [])
    try:
        globals_table = lua.table(lua.globals_addr, arrays=False)
    except (RuntimeError, ValueError):
        return empty
    ed = _child(lua, globals_table, "ed")
    controller = _child(lua, ed, "StageBattleController")
    params = _child(lua, controller, "params")
    view_type = params.get("viewType") if params else None
    if not isinstance(view_type, str):
        return empty
    # The stage of the battle being prepared, not the progress of the player (that is
    # ``StageController.stageModel._stageID``, which differs when an older stage is
    # replayed).
    stage_id = _int(params.get("stageID")) if params else None
    row = None
    config = _child(lua, globals_table, "config")
    stage_table = _child(lua, config, "StageTable")
    if stage_table is not None and stage_id is not None:
        row = _child(lua, stage_table, stage_id)
    label = row.get(_STAGE_LABEL_COLUMN) if row else None
    wave = _child(lua, controller, "waveConfig")
    deploy_limit = _int(wave.get("CanDeployNum")) if wave else None
    units: list[RawUnit] = []
    foreign = undecoded = 0
    if view_type == _PREPARE_VIEW:
        system = _child(lua, controller, "battleUnitSystem")
        unit_list = _child(lua, system, "unitList")
        for key in sorted(unit_list or {}, key=str):
            unit, kind = _raw_unit(lua, (unit_list or {})[key])
            if unit is not None:
                units.append(unit)
            elif kind == _FOREIGN:
                foreign += 1
            else:
                undecoded += 1
    return RawLineup(
        view_type=view_type,
        stage_id=stage_id,
        stage_label=label if isinstance(label, str) else None,
        is_boss=bool(row and row.get(_STAGE_BOSS_COLUMN) is True),
        deploy_limit=deploy_limit,
        units=units,
        foreign_units=foreign,
        undecoded_units=undecoded,
    )


def _refusal(raw: RawLineup) -> RamFormationResponse | None:
    """The answer when the lineup cannot be a preparation screen formation."""
    if raw.view_type != _PREPARE_VIEW:
        return RamFormationResponse(status="not_on_preparation")
    if raw.stage_label is None or not _STAGE_LABEL.fullmatch(raw.stage_label):
        return RamFormationResponse(
            status="unsupported_stage",
            message=f"stage label {raw.stage_label!r}",
            stage_id=raw.stage_id,
        )
    own = [unit for unit in raw.units if unit.camp == _OWN_CAMP]
    # The preparation screen only holds our deployed units. Enemies, or more units
    # than the field allows (summons), mean a fight is running: the list is no longer
    # the formation (measured live: 15 units on the screen, 33-52 during the fight).
    fighting = (
        raw.foreign_units > 0
        or len(own) != len(raw.units)
        or (raw.deploy_limit is not None and len(own) > raw.deploy_limit)
    )
    if fighting:
        return RamFormationResponse(status="not_on_preparation")
    if raw.undecoded_units > 0:
        # A unit that cannot be read must never be dropped quietly: the board would be
        # partial and still look fine.
        return RamFormationResponse(
            status="error",
            message=f"{raw.undecoded_units} units could not be read",
            stage=raw.stage_label,
            stage_id=raw.stage_id,
        )
    if not own:
        return RamFormationResponse(status="empty_field", stage=raw.stage_label)
    return None


def convert_lineup(
    raw: RawLineup, tatari_map: TatariMap, db: TatariDb
) -> RamFormationResponse:
    """Turn a raw lineup into the units of a server formation.

    Args:
        raw: The lineup read from the game.
        tatari_map: ``tatari_id <-> tid`` of the game species.
        db: The tatari database (every evolution id must be in it).

    Returns:
        ``ok`` with the units, or the status that says why there are none. Nothing
        is guessed: an unknown species or evolution answers ``unmapped_unit``.
    """
    refusal = _refusal(raw)
    if refusal is not None:
        return refusal
    own = [unit for unit in raw.units if unit.camp == _OWN_CAMP]
    tatari_of_tid = {tid: name for name, tid in tatari_map.items().items()}
    units: list[ViewUnit] = []
    for unit in own:
        tatari_id = tatari_of_tid.get(unit.tid)
        if tatari_id is None:
            return _unmapped(raw, f"species tid {unit.tid} is not mapped")
        evolution_id = f"{tatari_id}-{unit.evo_tid}{'g' if unit.shiny else ''}"
        sprite = db.get(evolution_id)
        if sprite is None:
            return _unmapped(raw, f"evolution {evolution_id} is not in the database")
        units.append(
            ViewUnit(
                row=_FIELD_SIZE + 1 - unit.grid_y,
                col=unit.grid_x,
                tatari_id=tatari_id,
                evolution_id=evolution_id,
                name=evolution_id,
                tier=sprite.tier,
                glitter=sprite.glitter,
            )
        )
    units.sort(key=lambda view_unit: (view_unit.row, view_unit.col))
    return RamFormationResponse(
        status="ok",
        stage=raw.stage_label,
        stage_id=raw.stage_id,
        is_boss=raw.is_boss,
        level=max(unit.level for unit in own),
        deploy_limit=raw.deploy_limit,
        units=units,
    )


def _unmapped(raw: RawLineup, message: str) -> RamFormationResponse:
    return RamFormationResponse(
        status="unmapped_unit",
        message=message,
        stage=raw.stage_label,
        stage_id=raw.stage_id,
    )


def _default_make_lua() -> LuaState:
    """Attach to the game on the ADB device of the current profile."""
    try:
        controller = AdbController()
        controller.resolve_display_targeting(_PACKAGE_NAME_PREFIXES)
    except Exception as error:
        raise _NoDeviceError(str(error)) from error
    memory = DeviceMemory(lambda command: controller.d.shell(command, encoding=None))
    memory.attach()
    return LuaState(memory)


def _failure(error: Exception) -> RamFormationResponse:
    """The answer for an error raised while reading the game."""
    if isinstance(error, _NoDeviceError):
        return RamFormationResponse(status="no_device", message=str(error))
    if isinstance(error, GameNotRunning):
        return RamFormationResponse(status="game_not_running")
    if isinstance(error, RootUnavailable):
        return RamFormationResponse(status="no_root", message=str(error))
    if isinstance(error, UnsupportedBuild):
        return RamFormationResponse(status="unsupported", message=str(error))
    logging.warning(f"Reading the formation from RAM failed: {error!r}")
    return RamFormationResponse(status="error", message=str(error))


def read_ram_formation(
    make_lua: Callable[[], LuaState] | None = None,
    api: TatariApi | None = None,
    tatari_map: TatariMap | None = None,
) -> RamFormationResponse:
    """Read the stage and the formation of the preparation screen from RAM.

    Args:
        make_lua: Builds the Lua decoder (default: the ADB device of the profile).
        api: Where the tatari database and its sprites come from.
        tatari_map: ``tatari_id <-> tid`` (default: the quick deploy mapping).

    Returns:
        The stage and units, or a status that says why they could not be read.
    """
    try:
        lua = (make_lua or _default_make_lua)()
        raw = read_raw_lineup(lua)
        db = (api or get_api()).db()
        answer = convert_lineup(raw, tatari_map or TatariMap(), db)
    except Exception as error:
        return _failure(error)
    if answer.status != "ok":
        return answer
    sprites: dict[str, str] = {}
    for unit in answer.units:
        sprite = db.get(unit.evolution_id)
        uri = sprite_data_uri(sprite.image_path) if sprite is not None else None
        if uri is not None:
            sprites[unit.evolution_id] = uri
    return answer.model_copy(update={"sprites": sprites})
