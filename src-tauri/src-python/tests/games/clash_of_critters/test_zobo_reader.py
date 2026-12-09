import struct
from typing import ClassVar

import pytest
from adb_auto_player.games.clash_of_critters.quick_formation import UnsupportedBuild
from adb_auto_player.games.clash_of_critters.zobo_room import reader
from adb_auto_player.games.clash_of_critters.zobo_room.reader import (
    TrapRoomReader,
    find_key_pointer,
    read_unit_tids,
)

TID_KEY = 0x9000
OTHER_KEY = 0x9100
NODE = 24
INT_TAG = 3
STRING_TAG = 4
TABLE_TYPE = 5


class FakeMemory:
    def __init__(self) -> None:
        self.data = bytearray(0x10000)
        self.prefetch_calls = 0

    def prefetch(self, ranges) -> None:
        self.prefetch_calls += 1
        list(ranges)

    def read(self, addr: int, size: int) -> bytes:
        return bytes(self.data[addr : addr + size])


def build_table(memory, address, node_address, entries) -> None:
    """Write a Lua table head and its nodes; entries are (key_ptr, int value)."""
    log2 = max(1, (len(entries) - 1).bit_length())
    head = bytearray(56)
    head[8] = TABLE_TYPE
    head[11] = log2
    struct.pack_into("<Q", head, 24, node_address)
    memory.data[address : address + 56] = head
    for index, (key_ptr, value) in enumerate(entries):
        node = bytearray(NODE)
        struct.pack_into("<q", node, 0, value)
        node[8] = INT_TAG
        node[9] = STRING_TAG
        struct.pack_into("<Q", node, 16, key_ptr)
        start = node_address + index * NODE
        memory.data[start : start + NODE] = node


def fake_units(tids, with_tid_key=True):
    memory = FakeMemory()
    addresses = []
    key = TID_KEY if with_tid_key else OTHER_KEY
    for index, tid in enumerate(tids.values()):
        address = 0x1000 + index * 0x100
        build_table(memory, address, 0x4000 + index * 0x100, [(key, tid)])
        addresses.append(address)
    return memory, addresses, TID_KEY


def test_read_unit_tids_batches_two_prefetches_and_reads_tids():
    memory, addresses, key = fake_units({101: 2008, 102: 1104, 103: 0})
    assert read_unit_tids(memory, addresses, key) == [2008, 1104, 0]
    assert memory.prefetch_calls == 2


def test_read_unit_tids_missing_key_gives_zero():
    memory, addresses, key = fake_units({101: 2008}, with_tid_key=False)
    assert read_unit_tids(memory, addresses, key) == [0]


def test_find_key_pointer_returns_the_interned_string_address():
    memory = FakeMemory()
    build_table(memory, 0x1000, 0x4000, [(OTHER_KEY, 5), (TID_KEY, 7)])

    class Lua:
        @staticmethod
        def string(ptr):
            return {OTHER_KEY: "_pathID", TID_KEY: "_unitTid"}[ptr]

    assert find_key_pointer(memory, Lua(), 0x1000, "_unitTid") == TID_KEY
    assert find_key_pointer(memory, Lua(), 0x1000, "nope") is None


# -- TrapRoomReader with injected fakes ---------------------------------------------
class FakeDeviceMemory:
    pid = 10
    cleared = 0
    calls: ClassVar[list] = []
    runs: ClassVar[tuple] = ()

    def __init__(self, shell, su="su -c") -> None:
        self.shell = shell

    @property
    def known_runs(self):
        return FakeDeviceMemory.runs

    def prefetch_known(self, runs) -> None:
        FakeDeviceMemory.calls.append(("known", tuple(runs)))

    def attach(self) -> int:
        return FakeDeviceMemory.pid

    def clear_cache(self) -> None:
        FakeDeviceMemory.cleared += 1
        FakeDeviceMemory.calls.append("clear")


class FakeLua:
    tables: ClassVar[dict] = {}

    def __init__(self, memory) -> None:
        pass

    def table(self, address, arrays=True):
        return FakeLua.tables[address]


@pytest.fixture
def patched(monkeypatch):
    FakeDeviceMemory.pid = 10
    FakeDeviceMemory.cleared = 0
    FakeDeviceMemory.calls = []
    FakeDeviceMemory.runs = ()
    FakeLua.tables = {
        100: {"_model": {"address": 200}},
        200: {
            "_dungeonID": 8,
            "_roomID": "30:627:8:5:2740",
            "_units": {"address": 300},
        },
        300: {1: {"address": 400}, 2: {"address": 401}, 3: {"address": 402}},
    }
    resolved = []

    def resolver(lua):
        resolved.append(1)
        return 100

    monkeypatch.setattr(reader, "DeviceMemory", FakeDeviceMemory)
    monkeypatch.setattr(reader, "LuaState", FakeLua)
    monkeypatch.setattr(reader, "resolve_controller", resolver)
    monkeypatch.setattr(reader, "find_key_pointer", lambda *a: TID_KEY)
    monkeypatch.setattr(
        reader,
        "read_unit_tids",
        lambda m, addresses, k: [{400: 2008, 402: 1104}.get(x, 0) for x in addresses],
    )
    return resolved


def test_read_returns_ready_state_and_drops_zero_tids(patched):
    state = TrapRoomReader(lambda cmd: "").read()
    assert state.arena == 8
    assert state.room_id == "30:627:8:5:2740"
    assert state.unit_tids == (2008, 1104)
    assert state.is_ready()
    assert FakeDeviceMemory.cleared == 1


def test_changed_pid_resolves_the_controller_again(patched):
    trap = TrapRoomReader(lambda cmd: "")
    trap.read()
    trap.read()
    assert len(patched) == 1
    FakeDeviceMemory.pid = 11
    trap.read()
    assert len(patched) == 2


def test_missing_units_raises_naming_the_field(patched):
    del FakeLua.tables[200]["_units"]
    with pytest.raises(UnsupportedBuild, match="_units"):
        TrapRoomReader(lambda cmd: "").read()


def test_missing_unit_tid_key_raises_naming_the_field(patched, monkeypatch):
    monkeypatch.setattr(reader, "find_key_pointer", lambda *a: None)
    with pytest.raises(UnsupportedBuild, match="_unitTid"):
        TrapRoomReader(lambda cmd: "").read()


def test_missing_model_gives_unready_state(patched):
    FakeLua.tables[100] = {}
    state = TrapRoomReader(lambda cmd: "").read()
    assert (state.arena, state.room_id, state.unit_tids) == (None, None, ())
    assert not state.is_ready()


def test_environment_marks_unverified_versions(monkeypatch):
    class Version:
        name = "9.9.9"

    monkeypatch.setattr(reader, "DeviceMemory", FakeDeviceMemory)
    monkeypatch.setattr(reader, "detect_game_version", lambda memory: Version())
    text = TrapRoomReader(lambda cmd: b"x86_64\n").environment()
    assert text == "game 9.9.9 (unverified), abi x86_64"
    Version.name = "0.53.1"
    text = TrapRoomReader(lambda cmd: b"x86_64\n").environment()
    assert text == "game 0.53.1 (verified), abi x86_64"


# -- fix round 1: bounded table size, typed fields ------------------------------------
class RecordingMemory(FakeMemory):
    def __init__(self) -> None:
        super().__init__()
        self.reads: list[int] = []
        self.prefetched: list[int] = []

    def read(self, addr: int, size: int) -> bytes:
        self.reads.append(addr)
        return super().read(addr, size)

    def prefetch(self, ranges) -> None:
        ranges = list(ranges)
        self.prefetched.extend(addr for addr, _ in ranges)
        super().prefetch(ranges)


def _huge_table(node_address: int = 0x4000) -> RecordingMemory:
    memory = RecordingMemory()
    build_table(memory, 0x1000, node_address, [(TID_KEY, 1)])
    memory.data[0x1000 + 11] = 17  # log2 above the cap
    return memory


def test_huge_log2_raises_runtime_error_before_reading_the_nodes_in_tids():
    memory = _huge_table()
    with pytest.raises(RuntimeError, match="implausible"):
        read_unit_tids(memory, [0x1000], TID_KEY)
    assert 0x4000 not in memory.reads
    assert 0x4000 not in memory.prefetched


def test_huge_log2_raises_runtime_error_before_reading_the_nodes_in_find_key():
    memory = _huge_table()
    with pytest.raises(RuntimeError, match="implausible"):
        find_key_pointer(memory, object(), 0x1000, "_unitTid")
    assert 0x4000 not in memory.reads


def test_wrong_typed_dungeon_id_raises_naming_the_field(patched):
    FakeLua.tables[200]["_dungeonID"] = "8"
    with pytest.raises(UnsupportedBuild, match="_dungeonID"):
        TrapRoomReader(lambda cmd: "").read()


def test_wrong_typed_room_id_raises_naming_the_field(patched):
    FakeLua.tables[200]["_roomID"] = 5
    with pytest.raises(UnsupportedBuild, match="_roomID"):
        TrapRoomReader(lambda cmd: "").read()


def test_non_table_model_raises_naming_the_field(patched):
    FakeLua.tables[100]["_model"] = 7
    with pytest.raises(UnsupportedBuild, match="_model"):
        TrapRoomReader(lambda cmd: "").read()


def test_non_table_units_entry_raises_naming_the_field(patched):
    FakeLua.tables[300][2] = "oops"
    with pytest.raises(UnsupportedBuild, match="_units"):
        TrapRoomReader(lambda cmd: "").read()


def test_missing_dungeon_id_gives_unready_state(patched):
    del FakeLua.tables[200]["_dungeonID"]
    state = TrapRoomReader(lambda cmd: "").read()
    assert state.arena is None
    assert not state.is_ready()


def test_missing_room_id_gives_unready_state(patched):
    del FakeLua.tables[200]["_roomID"]
    state = TrapRoomReader(lambda cmd: "").read()
    assert state.room_id is None
    assert not state.is_ready()


# -- bullet balance ----------------------------------------------------------------
BULLET_ITEM = 110008001
BALANCE = 114241
ENTRY = 1013


@pytest.fixture
def with_bullets(patched, monkeypatch):
    """The Lua heap of ``patched`` plus the path to the bullet balance."""
    # The own-player walk starts at the same globals table: keep it out of the count.
    monkeypatch.setattr(reader, "resolve_self_uid", lambda lua: None)

    def ref(address: int, kind: int = TABLE_TYPE) -> dict:
        return {"type": kind, "address": address}

    FakeLua.globals_addr = 1001
    FakeLua.visited = []
    FakeLua.tables.update(
        {
            1001: {"ed": ref(1002)},
            1002: {"Mvc": ref(1003)},
            1003: {"AppFacade": ref(1004)},
            1004: {"super": ref(1005)},
            1005: {"instanceMap": ref(1006)},
            1006: {"lua_core": ref(1007)},
            1007: {"model": ref(1008)},
            1008: {"proxyMap": ref(1009)},
            1009: {"ed.PlayerAssetModel": ref(1010)},
            1010: {"insideModel": ref(1011)},
            1011: {"insideMap": ref(1012)},
            1012: {BULLET_ITEM: ref(ENTRY)},
            ENTRY: {"amount": BALANCE},
        }
    )
    original = FakeLua.table

    def recording(self, address, arrays=True):
        FakeLua.visited.append(address)
        return original(self, address, arrays)

    FakeLua.table = recording
    yield patched
    FakeLua.table = original


def test_reader_reads_the_bullet_balance(with_bullets):
    trap = TrapRoomReader(lambda cmd: "")
    assert trap.read().bullets == BALANCE
    FakeLua.tables[ENTRY]["amount"] = BALANCE - 6
    first_walk = FakeLua.visited.count(1001)
    assert trap.read().bullets == BALANCE - 6
    assert first_walk == 1
    assert FakeLua.visited.count(1001) == 1  # entry address cached, no new walk


def test_reader_leaves_bullets_none_when_the_path_is_missing(with_bullets):
    del FakeLua.tables[1005]["instanceMap"]
    trap = TrapRoomReader(lambda cmd: "")
    first = trap.read()
    second = trap.read()
    assert first.bullets is None
    assert second.bullets is None
    assert first.is_ready()
    assert second.is_ready()
    assert (first.arena, first.unit_tids) == (8, (2008, 1104))
    assert FakeLua.visited.count(1001) == 1  # the failed walk is not repeated
    FakeDeviceMemory.pid = 11  # the game restarted: try again
    trap.read()
    assert FakeLua.visited.count(1001) == 2


def test_reader_leaves_bullets_none_when_the_amount_is_not_an_int(with_bullets):
    FakeLua.tables[ENTRY]["amount"] = "lots"
    state = TrapRoomReader(lambda cmd: "").read()
    assert state.bullets is None
    assert state.is_ready()


# -- fast scan: prefetch of the previous scan's runs -------------------------------
RUNS = ((0x1000, 56), (0x4000, 96))


def test_reader_prefetches_the_previous_scan_runs_before_decoding(patched):
    trap = TrapRoomReader(lambda cmd: "")
    cold = trap.read()
    assert FakeDeviceMemory.calls == ["clear"]  # nothing to prefetch on the first scan
    FakeDeviceMemory.runs = RUNS
    FakeDeviceMemory.calls.clear()
    warm = trap.read()
    assert FakeDeviceMemory.calls == ["clear", ("known", RUNS)]
    assert (warm.arena, warm.room_id, warm.unit_tids, warm.bullets) == (
        cold.arena,
        cold.room_id,
        cold.unit_tids,
        cold.bullets,
    )


def test_reader_stays_correct_when_the_cached_runs_are_stale(patched, monkeypatch):
    trap = TrapRoomReader(lambda cmd: "")
    trap.read()
    FakeDeviceMemory.runs = ((0xDEAD000, 8),)  # nothing of it exists any more
    # the unit table moved and a unit joined
    FakeLua.tables[200]["_units"] = {"address": 301}
    FakeLua.tables[301] = {1: {"address": 400}, 2: {"address": 401}, 3: {"address": 9}}
    monkeypatch.setattr(
        reader,
        "read_unit_tids",
        lambda m, a, k: [{400: 2008, 401: 1104, 9: 77}.get(x, 5) for x in a],
    )
    warm = trap.read()
    cold = TrapRoomReader(lambda cmd: "").read()
    assert warm.unit_tids == cold.unit_tids == (2008, 1104, 77)
    assert (warm.arena, warm.room_id) == (cold.arena, cold.room_id)


def _known_fetches() -> int:
    return sum(1 for call in FakeDeviceMemory.calls if call != "clear")


def test_reader_forgets_known_runs_on_error_and_on_pid_change(patched):
    FakeDeviceMemory.runs = RUNS
    trap = TrapRoomReader(lambda cmd: "")
    trap.read()
    trap.read()
    assert _known_fetches() == 1
    units = FakeLua.tables[200].pop("_units")
    with pytest.raises(UnsupportedBuild):
        trap.read()  # warm scan that fails
    FakeLua.tables[200]["_units"] = units
    FakeDeviceMemory.calls.clear()
    trap.read()  # after an error: cold
    assert _known_fetches() == 0
    trap.read()
    assert _known_fetches() == 1
    FakeDeviceMemory.pid = 11
    FakeDeviceMemory.calls.clear()
    trap.read()  # after a pid change: cold
    assert _known_fetches() == 0


def test_state_carries_the_scan_start_and_end(patched, monkeypatch):
    ticks = iter([10.0, 12.5, 12.5, 12.5])
    monkeypatch.setattr(reader.time, "monotonic", lambda: next(ticks))
    state = TrapRoomReader(lambda cmd: "").read()
    assert state.read_at == 10.0
    assert state.completed_at == 12.5
    assert state.finished_at() == 12.5


# -- incremental unit read, own player and lock target -------------------------------
SELF_UID = 77
CONTROLLER = 100
MODEL = 200
UNITS_TABLE = 300
PLAYERS = 500
PLAYER = 501
KNOWN_NEW_UNIT_CALLS = 3


class ByteMemory(FakeDeviceMemory):
    """Device memory over real table bytes that counts the batched device reads."""

    instance: "ByteMemory"

    def __init__(self, shell, su="su -c") -> None:
        super().__init__(shell, su)
        self.bytes = FakeMemory()
        ByteMemory.instance = self

    def prefetch(self, ranges) -> None:
        self.bytes.prefetch(ranges)

    def read(self, addr: int, size: int) -> bytes:
        return self.bytes.read(addr, size)

    @property
    def device_calls(self) -> int:
        return self.bytes.prefetch_calls


class Heap:
    """A Trap room whose unit tables are real bytes, so device calls are counted."""

    def __init__(self, memory: ByteMemory, trap: TrapRoomReader) -> None:
        self.memory = memory
        self.trap = trap
        self.slots = 0
        FakeLua.tables[CONTROLLER] = {
            "_model": {"address": MODEL},
            "_isLockShooting": True,
        }
        FakeLua.tables[MODEL] = {
            "_dungeonID": 8,
            "_roomID": "30:627:8:5:2740",
            "_units": {"address": UNITS_TABLE},
            "_players": {"address": PLAYERS},
        }
        FakeLua.tables[UNITS_TABLE] = {}
        FakeLua.tables[PLAYERS] = {SELF_UID: {"address": PLAYER}}
        FakeLua.tables[PLAYER] = {"_lockTargetID": 0}

    def add(self, uid: int, tid: int) -> None:
        index = self.slots
        self.slots += 1
        address = 0x1000 + index * 0x100
        build_table(
            self.memory.bytes, address, 0x4000 + index * 0x100, [(TID_KEY, tid)]
        )
        FakeLua.tables[UNITS_TABLE][uid] = {"address": address}

    def remove(self, uid: int) -> None:
        del FakeLua.tables[UNITS_TABLE][uid]

    def aim(self, uid: int) -> None:
        FakeLua.tables[PLAYER]["_lockTargetID"] = uid


@pytest.fixture
def heap(monkeypatch):
    FakeDeviceMemory.pid = 10
    FakeDeviceMemory.cleared = 0
    FakeDeviceMemory.calls = []
    FakeDeviceMemory.runs = ()
    FakeLua.tables = {CONTROLLER: {}}
    monkeypatch.setattr(reader, "DeviceMemory", ByteMemory)
    monkeypatch.setattr(reader, "LuaState", FakeLua)
    monkeypatch.setattr(reader, "resolve_controller", lambda lua: CONTROLLER)
    monkeypatch.setattr(reader, "find_key_pointer", lambda *a: TID_KEY)
    monkeypatch.setattr(reader, "resolve_self_uid", lambda lua: SELF_UID)
    trap = TrapRoomReader(lambda cmd: "")
    trap.read()  # creates the memory
    return Heap(ByteMemory.instance, trap)


def _scan(heap) -> tuple:
    before = heap.memory.device_calls
    state = heap.trap.read()
    return state, heap.memory.device_calls - before


def test_incremental_scan_reads_only_new_units(heap):
    for uid, tid in ((1, 2008), (2, 1104), (3, 1105)):
        heap.add(uid, tid)
    cold, cold_calls = _scan(heap)
    heap.add(4, 1106)
    warm, warm_calls = _scan(heap)
    again, again_calls = _scan(heap)
    assert cold.unit_tids == (2008, 1104, 1105)
    assert cold_calls == 2
    assert warm_calls <= KNOWN_NEW_UNIT_CALLS  # the batched prefetches of one unit
    assert again_calls == 0
    expected = (2008, 1104, 1105, 1106)
    assert warm.unit_tids == again.unit_tids == expected
    heap.trap.close()
    assert _scan(heap)[0].unit_tids == expected  # same as a cold scan


def test_incremental_scan_drops_units_that_left(heap):
    for uid, tid in ((1, 2008), (2, 1104)):
        heap.add(uid, tid)
    _scan(heap)
    heap.remove(1)
    state, calls = _scan(heap)
    assert state.unit_tids == (1104,)
    assert calls == 0
    assert set(heap.trap._unit_cache) == {2}


def test_incremental_scan_rereads_a_uid_whose_table_address_changed(heap):
    heap.add(1, 1104)
    _scan(heap)
    heap.add(1, 2008)  # another table under the same uid: the old tid is stale
    state, calls = _scan(heap)
    assert state.unit_tids == (2008,)
    assert calls == 2


def test_unit_cache_is_cleared_on_pid_change_error_and_close(heap):
    heap.add(1, 2008)
    _scan(heap)
    assert heap.trap._unit_cache
    heap.trap.close()
    assert heap.trap._unit_cache == {}
    _scan(heap)
    assert heap.trap._unit_cache
    saved = FakeLua.tables[MODEL].pop("_units")
    with pytest.raises(UnsupportedBuild):
        heap.trap.read()
    assert heap.trap._unit_cache == {}
    FakeLua.tables[MODEL]["_units"] = saved
    _, calls = _scan(heap)
    assert calls == 2  # read again after the error
    FakeDeviceMemory.pid = 11
    state, calls = _scan(heap)
    assert state.unit_tids == (2008,)
    assert calls == 2  # read again after the pid change


def test_reader_fills_lock_target_tid_from_the_own_player(heap):
    heap.add(1, 2008)
    heap.add(2, 2001)
    heap.aim(2)
    state, _ = _scan(heap)
    assert state.lock_shooting is True
    assert state.lock_target_tid == 2001
    heap.aim(1)
    assert _scan(heap)[0].lock_target_tid == 2008
    FakeLua.tables[CONTROLLER]["_isLockShooting"] = False
    assert _scan(heap)[0].lock_shooting is False


def test_reader_lock_target_is_none_for_zero_missing_or_unknown_player(heap):
    heap.add(1, 2008)
    heap.aim(0)
    assert _scan(heap)[0].lock_target_tid is None  # no target
    heap.aim(99)
    assert _scan(heap)[0].lock_target_tid is None  # not in _units
    heap.aim(1)
    FakeLua.tables[PLAYERS].clear()
    assert _scan(heap)[0].lock_target_tid is None  # own player not in _players
    FakeLua.tables[PLAYERS][SELF_UID] = {"address": PLAYER}
    assert _scan(heap)[0].lock_target_tid == 2008
    del FakeLua.tables[CONTROLLER]["_isLockShooting"]
    assert _scan(heap)[0].lock_shooting is None


def test_reader_without_self_uid_still_reads_the_room(heap, monkeypatch):
    resolved = []

    def failing(lua):
        resolved.append(1)

    monkeypatch.setattr(reader, "resolve_self_uid", failing)
    heap.trap._self_uid = None
    heap.trap._self_failed = False
    heap.add(1, 2008)
    heap.aim(1)
    first, _ = _scan(heap)
    second, _ = _scan(heap)
    assert first.is_ready()
    assert (first.unit_tids, first.lock_target_tid) == ((2008,), None)
    assert second.lock_target_tid is None
    assert len(resolved) == 1  # the failure is remembered
    FakeDeviceMemory.pid = 11  # a new game process: look again
    _scan(heap)
    assert len(resolved) == 2


def test_resolve_self_uid_walks_the_player_model():
    def ref(address: int) -> dict:
        return {"type": TABLE_TYPE, "address": address}

    tables = {
        1: {"ed": ref(2)},
        2: {"Mvc": ref(3)},
        3: {"AppFacade": ref(4)},
        4: {"instanceMap": ref(5)},
        5: {"lua_core": ref(6)},
        6: {"model": ref(7)},
        7: {"proxyMap": ref(8)},
        8: {"ed.PlayerModel": ref(9)},
        9: {"_uid": 43331143},
    }

    class Lua:
        globals_addr = 1

        @staticmethod
        def table(address, arrays=True):
            return tables[address]

    assert reader.resolve_self_uid(Lua()) == 43331143
    tables[9]["_uid"] = "x"
    assert reader.resolve_self_uid(Lua()) is None
    del tables[8]["ed.PlayerModel"]
    assert reader.resolve_self_uid(Lua()) is None
