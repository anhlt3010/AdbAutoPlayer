"""Read the live Trap battle room (Zobo hunt) from the game's Lua heap.

Read only: nothing is ever written to the game's memory.
"""

import struct
import time
from collections.abc import Sequence

try:
    from adb_auto_player.games.clash_of_critters.quick_formation import (
        UnsupportedBuild,
        detect_game_version,
    )
    from adb_auto_player.games.clash_of_critters.quick_formation.luastate import (
        LuaState,
    )
    from adb_auto_player.games.clash_of_critters.quick_formation.memory import (
        DeviceMemory,
        Shell,
    )
except ImportError:  # run as ``python -m zobo_room`` from games/clash_of_critters/
    from quick_formation import UnsupportedBuild, detect_game_version
    from quick_formation.luastate import LuaState
    from quick_formation.memory import DeviceMemory, Shell

from .state import RoomState

VERIFIED_VERSIONS = ("0.53.1",)

_HEAD_SIZE = 56
_NODE_SIZE = 24
_NODE_POINTER_OFFSET = 24
_LOG2_SIZE_OFFSET = 11
_VALUE_TAG_OFFSET = 8
_KEY_TAG_OFFSET = 9
_KEY_POINTER_OFFSET = 16
_TAG_MASK = 15
_TAG_INTEGER = 3
_TAG_STRING = 4
_MAX_LOG2_SIZE = 16  # the biggest table seen (``ed``) is 2**12 nodes

_UNIT_TID = "_unitTid"
_PLAYERS = "_players"
_LOCK_TARGET = "_lockTargetID"
_LOCK_SHOOTING = "_isLockShooting"
_CONTROLLER = "TrapBattleController"

_LUA_TTABLE = 5
_PARENT_KEYS = ("super", "super1", "__supers", "Supers")
_MAX_PARENT_DEPTH = 4
_BULLET_ITEM_ID = 110008001
_AMOUNT = "amount"
_PLAYER_MODEL = "ed.PlayerModel"
_PLAYER_UID = "_uid"
# Keys from ``_G.ed`` to the table of the bullet item (after ``instanceMap``).
_CORE_MODEL_PATH = ("lua_core", "model")
_BALANCE_PATH = (
    "proxyMap",
    "ed.PlayerAssetModel",
    "insideModel",
    "insideMap",
    _BULLET_ITEM_ID,
)


def _node_array(head: bytes) -> tuple[int, int]:
    """Return (address of the node array, node count) of a table head.

    Raises:
        RuntimeError: When the head claims an implausible size (a bad read); the
            node array is then never read.
    """
    node = struct.unpack_from("<Q", head, _NODE_POINTER_OFFSET)[0]
    log2 = head[_LOG2_SIZE_OFFSET]
    if log2 > _MAX_LOG2_SIZE:
        raise RuntimeError("implausible table size")
    return node, 1 << log2


def find_key_pointer(memory, lua, table_address: int, name: str) -> int | None:
    """Return the address of the interned string ``name`` used as a key of a table.

    Args:
        memory: Device memory (``read``).
        lua: Lua view with ``string(address)``.
        table_address: Address of a Lua table.
        name: The key to look for.

    Returns:
        The key's string address (the same for every table using the key), or None.
    """
    node, count = _node_array(memory.read(table_address, _HEAD_SIZE))
    raw = memory.read(node, count * _NODE_SIZE)
    for index in range(count):
        offset = index * _NODE_SIZE
        if (
            raw[offset + _KEY_TAG_OFFSET] & _TAG_MASK == _TAG_STRING
            and raw[offset + _VALUE_TAG_OFFSET] & _TAG_MASK
        ):
            pointer = struct.unpack_from("<Q", raw, offset + _KEY_POINTER_OFFSET)[0]
            if lua.string(pointer) == name:
                return pointer
    return None


def read_unit_tids(memory, addresses: Sequence[int], tid_key: int) -> list[int]:
    """Read ``_unitTid`` of many unit tables with two batched device reads.

    Args:
        memory: Device memory (``prefetch`` and ``read``).
        addresses: Addresses of the unit tables.
        tid_key: String address of the key ``_unitTid`` (``find_key_pointer``).

    Returns:
        The tid of each table, 0 when a table has no ``_unitTid``.
    """
    if not addresses:
        return []
    memory.prefetch([(address, _HEAD_SIZE) for address in addresses])
    arrays = [_node_array(memory.read(address, _HEAD_SIZE)) for address in addresses]
    memory.prefetch([(node, count * _NODE_SIZE) for node, count in arrays])
    tids = []
    for node, count in arrays:
        raw = memory.read(node, count * _NODE_SIZE)
        tid = 0
        for index in range(count):
            offset = index * _NODE_SIZE
            if (
                raw[offset + _KEY_TAG_OFFSET] & _TAG_MASK == _TAG_STRING
                and raw[offset + _VALUE_TAG_OFFSET] & _TAG_MASK == _TAG_INTEGER
                and struct.unpack_from("<Q", raw, offset + _KEY_POINTER_OFFSET)[0]
                == tid_key
            ):
                tid = struct.unpack_from("<q", raw, offset)[0]
        tids.append(tid)
    return tids


def resolve_controller(lua) -> int:
    """Return the address of ``_G.ed.TrapBattleController`` (full decode of ``ed``).

    Raises:
        UnsupportedBuild: When ``ed`` or the controller is not found.
    """
    globals_table = lua.table(lua.globals_addr, arrays=False)
    ed_ref = globals_table.get("ed")
    if not isinstance(ed_ref, dict):
        raise UnsupportedBuild("_G.ed not found")
    controller = lua.table(ed_ref["address"], arrays=False).get(_CONTROLLER)
    if not isinstance(controller, dict):
        raise UnsupportedBuild(f"{_CONTROLLER} not found in _G.ed")
    return controller["address"]


def _table_field(lua, owner: dict, name: str) -> dict | None:
    """Decode the table under ``name``: None when absent, an error if not a table."""
    reference = owner.get(name)
    if reference is None:
        return None
    if not isinstance(reference, dict):
        raise UnsupportedBuild(f"{name} is not a table ({type(reference).__name__})")
    return lua.table(reference["address"])


def _child_address(owner: dict, key: str | int) -> int:
    """Return the address of the table under ``key`` of a decoded table.

    Raises:
        UnsupportedBuild: When the key is missing or not a table reference.
    """
    reference = owner.get(key)
    if not isinstance(reference, dict):
        raise UnsupportedBuild(f"{key} not found on the bullet balance path")
    return reference["address"]


def _find_instance_map(lua, table: dict) -> dict | None:
    """Return ``instanceMap`` of a class table or of a parent class (depth 4)."""
    seen: set[int] = set()
    level = [table]
    for _ in range(_MAX_PARENT_DEPTH + 1):
        parents = []
        for current in level:
            found = current.get("instanceMap")
            if isinstance(found, dict):
                return found
            for key in _PARENT_KEYS:
                parent = current.get(key)
                if (
                    isinstance(parent, dict)
                    and parent.get("type") == _LUA_TTABLE
                    and parent["address"] not in seen
                ):
                    seen.add(parent["address"])
                    parents.append(lua.table(parent["address"], arrays=False))
        if not parents:
            return None
        level = parents
    return None


def _core_model_address(lua) -> int:
    """Return the address of ``lua_core.model`` of the ``ed.Mvc.AppFacade`` instance.

    Raises:
        UnsupportedBuild: When a step of the path is missing or not a table.
    """
    current = lua.table(lua.globals_addr, arrays=False)
    for name in ("ed", "Mvc", "AppFacade"):
        current = lua.table(_child_address(current, name), arrays=False)
    instance_map = _find_instance_map(lua, current)
    if instance_map is None:
        raise UnsupportedBuild("instanceMap not found on the AppFacade")
    address = instance_map["address"]
    for name in _CORE_MODEL_PATH:
        address = _child_address(lua.table(address, arrays=False), name)
    return address


def resolve_bullet_entry(lua) -> int:
    """Return the address of the bullet item table (it holds ``amount``).

    Walks ``_G.ed.Mvc.AppFacade`` -> ``instanceMap['lua_core'].model.proxyMap
    ['ed.PlayerAssetModel'].insideModel.insideMap[110008001]``.

    Raises:
        UnsupportedBuild: When a step of the path is missing or not a table.
    """
    address = _core_model_address(lua)
    for name in _BALANCE_PATH:
        address = _child_address(lua.table(address, arrays=False), name)
    return address


def resolve_self_uid(lua) -> int | None:
    """Return the player id of the account (the own entry of ``_players``).

    Reads ``_uid`` of ``ed.PlayerModel`` in the ``proxyMap`` of the AppFacade's
    ``lua_core`` (verified live: it equals the key of the own player in the
    Trap battle model's ``_players``). Never raises.

    Returns:
        The id, None when the path is missing or the value is not a positive int.
    """
    try:
        address = _core_model_address(lua)
        for name in ("proxyMap", _PLAYER_MODEL):
            address = _child_address(lua.table(address, arrays=False), name)
        uid = lua.table(address, arrays=False).get(_PLAYER_UID)
    except Exception:
        return None
    if isinstance(uid, bool) or not isinstance(uid, int) or uid <= 0:
        return None
    return uid


def read_bullets(lua, entry: int) -> int | None:
    """Return ``amount`` of the bullet item table, None when it is not an int."""
    amount = lua.table(entry, arrays=False).get(_AMOUNT)
    if isinstance(amount, bool) or not isinstance(amount, int):
        return None
    return amount


class TrapRoomReader:
    """Reads the Trap battle room of the running game."""

    def __init__(self, shell: Shell, *, su: str = "su -c") -> None:
        self._shell = shell
        self._memory = DeviceMemory(shell, su=su)
        self._pid = 0
        self._lua = None
        self._controller: int | None = None
        self._tid_key: int | None = None
        self._bullet_entry: int | None = None
        self._bullets_failed = False
        self._self_uid: int | None = None
        self._self_failed = False
        # uid -> (table address, tid) of the units decoded so far (non-zero tids).
        self._unit_cache: dict[int, tuple[int, int]] = {}
        self._warm = False  # the runs of the last scan are worth prefetching

    def environment(self) -> str:
        """Return a short text such as ``game 0.53.1 (verified), abi x86_64``."""
        version = detect_game_version(self._memory)
        name = version.name if version else "unknown"
        status = "verified" if name in VERIFIED_VERSIONS else "unverified"
        try:
            out = self._shell("getprop ro.product.cpu.abi")
            abi = (
                out.decode("utf-8", "replace")
                if isinstance(out, (bytes, bytearray))
                else str(out)
            ).strip()
        except Exception:
            abi = ""
        return f"game {name} ({status}), abi {abi or 'unknown'}"

    def close(self) -> None:
        """Drop the cached state (the shell, if any, belongs to the caller)."""
        self._lua = None
        self._controller = None
        self._tid_key = None
        self._bullet_entry = None
        self._bullets_failed = False
        self._self_uid = None
        self._self_failed = False
        self._unit_cache = {}
        self._warm = False
        self._pid = 0

    def read(self) -> RoomState:
        """Read the room now.

        A missing ``_model``, ``_dungeonID`` or ``_roomID`` is not an error (Lua
        does not store nil): the state is just not ready.

        Raises:
            UnsupportedBuild: A field has another shape or type than expected
                (``_units`` missing, ``_unitTid`` not found, ``_model`` or a
                ``_units`` entry not a table, ``_dungeonID`` not an int,
                ``_roomID`` not a str): the build drifted.
            GameNotRunning: The game process was not found.
            RootUnavailable: The device shell has no root.
            RuntimeError: A transient bad read (unreadable memory, implausible
                table size); reading again may work.
        """
        read_at = time.monotonic()
        warm, self._warm = self._warm, False  # any exception below forgets the runs
        pid = self._memory.attach()
        if pid != self._pid:
            self._pid = pid
            self._lua = None
            self._controller = None
            self._tid_key = None
            self._bullet_entry = None
            self._bullets_failed = False
            self._self_uid = None
            self._self_failed = False
            self._unit_cache = {}
            warm = False
        if self._lua is None:
            self._lua = LuaState(self._memory)
        if self._controller is None:
            self._controller = resolve_controller(self._lua)
        lua = self._lua
        self._resolve_bullets(lua)  # before clear_cache: ``ed`` pages are warm
        self._memory.clear_cache()
        try:
            state = self._decode(lua, read_at, warm)
        except BaseException:
            self._unit_cache = {}
            raise
        self._warm = True
        return state

    def _decode(self, lua, read_at: float, warm: bool) -> RoomState:
        """Decode the room; the pages of the previous scan are fetched first.

        Decoding still chases the pointers through fresh pages, so a moved table
        only costs the normal extra fetch: correctness never depends on the
        prefetched addresses.
        """
        if warm:
            self._memory.prefetch_known(self._memory.known_runs)
        controller = lua.table(self._controller)
        bullets = self._read_bullets(lua)
        model = _table_field(lua, controller, "_model")
        if model is None:
            return RoomState(None, None, (), read_at, bullets, time.monotonic())
        units = _table_field(lua, model, "_units")
        if units is None:
            raise UnsupportedBuild("_units not found in the trap battle model")
        arena = model.get("_dungeonID")
        if arena is not None and (
            isinstance(arena, bool) or not isinstance(arena, int)
        ):
            raise UnsupportedBuild(f"_dungeonID is not an int ({type(arena).__name__})")
        room_id = model.get("_roomID")
        if room_id is not None and not isinstance(room_id, str):
            raise UnsupportedBuild(f"_roomID is not a str ({type(room_id).__name__})")
        tid_by_uid = self._read_units(lua, units)
        tids = tuple(tid for tid in tid_by_uid.values() if tid)
        lock_target = self._lock_target_tid(lua, model, tid_by_uid)
        lock_shooting = controller.get(_LOCK_SHOOTING)
        if not isinstance(lock_shooting, bool):
            lock_shooting = None
        return RoomState(
            arena,
            room_id,
            tids,
            read_at,
            bullets,
            time.monotonic(),
            lock_shooting,
            lock_target,
        )

    def _read_units(self, lua, units: dict) -> dict:
        """Return uid -> tid of every unit of ``_units`` (0 for an empty slot).

        A unit keeps its table address for its lifetime, so only uids that are new
        or whose address changed are read from the device; the others reuse the
        tid of the previous scan. Uids that left ``_units`` are dropped.

        Raises:
            UnsupportedBuild: A ``_units`` entry is not a table or ``_unitTid`` is
                not found.
        """
        entries: dict = {}
        for uid, value in units.items():
            if not isinstance(value, dict):
                raise UnsupportedBuild("a _units entry is not a table")
            entries[uid] = value["address"]
        cache = self._unit_cache
        fresh = [
            uid
            for uid, address in entries.items()
            if uid not in cache or cache[uid][0] != address
        ]
        read: dict = {}
        if fresh:
            if self._tid_key is None:
                self._tid_key = find_key_pointer(
                    self._memory, lua, entries[fresh[0]], _UNIT_TID
                )
                if self._tid_key is None:
                    raise UnsupportedBuild(f"{_UNIT_TID} not found in a trap unit")
            values = read_unit_tids(
                self._memory, [entries[uid] for uid in fresh], self._tid_key
            )
            read = dict(zip(fresh, values, strict=True))
        kept: dict = {}
        tid_by_uid: dict = {}
        for uid, address in entries.items():
            tid = read[uid] if uid in read else cache[uid][1]
            tid_by_uid[uid] = tid
            if tid:  # an empty slot is read again: it may be filled later
                kept[uid] = (address, tid)
        self._unit_cache = kept
        return tid_by_uid

    def _lock_target_tid(self, lua, model: dict, tid_by_uid: dict) -> int | None:
        """Return the tid of the unit the own player's lock aims at (never raises).

        None when the own player is unknown, has no target (0), or the target is
        not in ``_units``.
        """
        try:
            if self._self_uid is None and not self._self_failed:
                self._self_uid = resolve_self_uid(lua)
                self._self_failed = self._self_uid is None
            if self._self_uid is None:
                return None
            players = _table_field(lua, model, _PLAYERS)
            if players is None:
                return None
            player = players.get(self._self_uid)
            if not isinstance(player, dict):
                return None
            target = lua.table(player["address"]).get(_LOCK_TARGET)
            if isinstance(target, bool) or not isinstance(target, int) or not target:
                return None
            return tid_by_uid.get(target) or None
        except Exception:
            return None

    def _resolve_bullets(self, lua) -> None:
        """Find the bullet item once per game process; a failure is remembered."""
        if self._bullet_entry is not None or self._bullets_failed:
            return
        try:
            self._bullet_entry = resolve_bullet_entry(lua)
        except Exception:
            self._bullets_failed = True

    def _read_bullets(self, lua) -> int | None:
        """Return the bullet balance, None when it cannot be read (never raises)."""
        if self._bullet_entry is None:
            return None
        try:
            return read_bullets(lua, self._bullet_entry)
        except Exception:
            return None
