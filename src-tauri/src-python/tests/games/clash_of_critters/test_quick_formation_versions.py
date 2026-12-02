"""Tests of the Quick Deploy patcher plan, the game version and its messages."""

import unittest
import unittest.mock

from adb_auto_player.games.clash_of_critters.quick_formation import (
    VERIFIED_VERSIONS,
    GameVersion,
    QuickDeployer,
    UnsupportedBuild,
)
from adb_auto_player.games.clash_of_critters.quick_formation import luabc as bc
from adb_auto_player.games.clash_of_critters.quick_formation.gameinfo import (
    parse_apk_version,
    parse_resource_version,
)
from adb_auto_player.games.clash_of_critters.quick_formation.luastate import (
    LuaMemory,
    Proto,
)
from adb_auto_player.games.clash_of_critters.quick_formation.patcher import (
    FormationPatcher,
    Plan,
    build_code,
    looks_patched,
    make_plan,
)

# Constants of AutoLineup in the game 0.52.1.
_CONSTS_0_52 = (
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
)
_UNITS = ({"row": 1, "col": 1, "tatari_id": "rock-5"},)
_DETECT = (
    "adb_auto_player.games.clash_of_critters.quick_formation.deployer."
    "detect_game_version"
)


def _proto(consts: tuple, code_size: int = 177) -> Proto:
    return Proto(1, 2, code_size, 3, len(consts), consts)


class PlanTests(unittest.TestCase):
    def test_the_game_0_52_uses_the_last_two_constants_as_slots(self):
        self.assertEqual(make_plan(_proto(_CONSTS_0_52)), Plan(1, 5, 21, 20))

    def test_constants_are_found_by_name_not_by_position(self):
        consts = ("a", "b", "GetAutoPetList", "c", "OnClickClearAllUnit", "d", "e")
        plan = make_plan(_proto(consts))
        self.assertEqual((plan.k_clear, plan.k_pets), (4, 2))
        self.assertEqual(plan.slots, (6, 5))

    def test_a_missing_method_refuses_the_build(self):
        consts = tuple(c for c in _CONSTS_0_52 if c != "GetAutoPetList")
        with self.assertRaises(UnsupportedBuild) as caught:
            make_plan(_proto(consts))
        self.assertIn("GetAutoPetList", str(caught.exception))

    def test_a_function_too_short_for_15_units_is_refused(self):
        with self.assertRaises(UnsupportedBuild):
            make_plan(_proto(_CONSTS_0_52, code_size=50))

    def test_the_code_uses_the_planned_constants(self):
        plan = make_plan(_proto(_CONSTS_0_52))
        code = build_code([(5, 1, 1)], plan.k_clear, plan.k_pets, *plan.slots)
        self.assertEqual(code[0] >> 24, plan.k_clear)  # SELF OnClickClearAllUnit
        self.assertEqual(code[2] >> 24, plan.k_pets)  # SELF GetAutoPetList
        getfields = [w for w in code if w & 127 == bc.op("GETFIELD")]
        self.assertEqual([w >> 24 for w in getfields], [plan.slot_tid, plan.slot_add])

    def test_patched_and_original_code_are_told_apart(self):
        self.assertTrue(looks_patched(build_code([(5, 1, 1)])))
        original = [bc.abc("EQK", 1, 0, 0, 1), bc.sj("JMP", 1), 0]
        self.assertFalse(looks_patched(original))
        self.assertFalse(looks_patched([]))


class _FlatMemory:
    """Flat fake of ``DeviceMemory``: reads, aligned writes, one process."""

    def __init__(self, size: int = 0x6000) -> None:
        self.image = bytearray(size)

    def attach(self) -> int:
        return 1

    def read(self, addr: int, size: int) -> bytes:
        return bytes(self.image[addr : addr + size])

    def u64(self, addr: int) -> int:
        return int.from_bytes(self.read(addr, 8), "little")

    def write(self, addr: int, data: bytes) -> None:
        if addr % 4 or len(data) % 4:
            raise ValueError("writes must be 4-byte aligned")
        self.image[addr : addr + len(data)] = data


_AUTO, _AUTO_CODE, _AUTO_K, _HOST_CODE = 0x1000, 0x2000, 0x3000, 0x4000
_AUTO_SIZE, _HOST_SIZE = 56, 120  # the game 0.53.1 shortened AutoLineup to 56


def _hosted_world(stack: int = 5):
    """Memory with a short AutoLineup (as in the game 0.53.1) and a long host."""
    memory = _FlatMemory()
    memory.image[_AUTO + 12 : _AUTO + 16] = bytes([0, 0, stack, 0])
    memory.image[_AUTO + 64 : _AUTO + 72] = _AUTO_CODE.to_bytes(8, "little")
    memory.image[_AUTO_CODE : _AUTO_CODE + _AUTO_SIZE * 4] = b"\x00" * (_AUTO_SIZE * 4)
    memory.image[_HOST_CODE : _HOST_CODE + _HOST_SIZE * 4] = b"\xaa" * (_HOST_SIZE * 4)
    memory.image[_AUTO_K : _AUTO_K + 22 * 16] = bytes(range(256))[: 22 * 16]
    auto = Proto(
        _AUTO, _AUTO_CODE, _AUTO_SIZE, _AUTO_K, 22, _CONSTS_0_52, max_stack=stack
    )
    host = Proto(0x1800, _HOST_CODE, _HOST_SIZE, 0x3800, 1, ("x",))
    patcher = FormationPatcher(memory)
    patcher._pid, patcher._auto = 1, auto
    patcher._plan = make_plan(auto, host)
    patcher._donors = {"tid": b"\x01" * 16, "AddUnitToGrid": b"\x02" * 16}
    patcher._record_pristine({})
    return memory, patcher


class HostedPlanTests(unittest.TestCase):
    """AutoLineup of the game 0.53.1 (56 instructions) cannot hold 15 units."""

    def test_a_short_function_uses_a_longer_host(self):
        auto = Proto(1, 2, 56, 3, len(_CONSTS_0_52), _CONSTS_0_52)
        host = Proto(9, 10, 120, 11, 1, ("x",))
        plan = make_plan(auto, host)
        self.assertTrue(plan.hosted)
        self.assertEqual((plan.host_code, plan.host_size), (10, 120))

    def test_a_long_function_keeps_its_own_code(self):
        host = Proto(9, 10, 500, 11, 1, ("x",))
        self.assertFalse(make_plan(_proto(_CONSTS_0_52), host).hosted)

    def test_no_host_or_a_short_host_refuses_the_build(self):
        auto = Proto(1, 2, 56, 3, len(_CONSTS_0_52), _CONSTS_0_52)
        with self.assertRaises(UnsupportedBuild):
            make_plan(auto)
        with self.assertRaises(UnsupportedBuild):
            make_plan(auto, Proto(9, 10, 60, 11, 1, ("x",)))

    def test_the_function_itself_is_not_its_own_host(self):
        auto = Proto(1, 2, 56, 3, len(_CONSTS_0_52), _CONSTS_0_52)
        with self.assertRaises(UnsupportedBuild):
            make_plan(auto, auto)


class _FakeLua:
    """Just enough of ``LuaState`` for ``FormationPatcher._find_host``."""

    def __init__(self, sizes: dict[int, int]) -> None:
        self._sizes = sizes

    def find_function(self, table: dict, name: str):
        return None

    def closure_proto(self, address: int) -> Proto:
        return Proto(address, address + 1, self._sizes[address], 0, 0, ())


class FindHostTests(unittest.TestCase):
    def _host(self, functions: dict[str, int]) -> int | None:
        """Address of the chosen host; each function's address is its list index."""
        module = {
            name: {"tag": 0x46, "address": i + 1}  # 0x46: collectable Lua closure
            for i, name in enumerate(functions)
        }
        sizes = {i + 1: size for i, size in enumerate(functions.values())}
        sizes[99] = 56
        patcher = FormationPatcher(_FlatMemory())
        auto = Proto(99, 100, 56, 0, 0, ())
        found = patcher._find_host(_FakeLua(sizes), module, auto)
        return found.address if found else None

    def test_a_setup_function_beats_busy_ones(self):
        # Game 0.53.1: only these module functions are long enough for 15 units.
        host = self._host(
            {
                "OnTouchEnded": 114,
                "InitUIRef": 129,
                "Show": 90,
                "AutoLineup": 56,
                "FitPrepareCamera": 319,
            }
        )
        self.assertEqual(host, 2)  # InitUIRef

    def test_the_shortest_long_enough_setup_function_is_used(self):
        self.assertEqual(self._host({"BigSetup": 300, "SmallSetup": 100}), 2)

    def test_busy_functions_are_used_when_nothing_else_fits(self):
        self.assertEqual(self._host({"OnTouchEnded": 114, "Show": 90}), 2)

    def test_too_short_functions_give_no_host(self):
        self.assertIsNone(self._host({"InitUIRef": 60, "Show": 50}))

    def test_a_c_function_is_not_a_host(self):
        module = {"Native": {"tag": 0x16, "address": 1}}  # light C function
        patcher = FormationPatcher(_FlatMemory())
        auto = Proto(99, 100, 56, 0, 0, ())
        self.assertIsNone(patcher._find_host(_FakeLua({1: 500}), module, auto))


class HostedInstallTests(unittest.TestCase):
    def test_install_redirects_the_code_pointer_and_restore_undoes_it(self):
        memory, patcher = _hosted_world()
        before = bytes(memory.image)
        size = patcher.install([(5, 1, 1), (6, 2, 1)])
        words = build_code([(5, 1, 1), (6, 2, 1)], *_slots(patcher))
        self.assertEqual(size, len(words))
        self.assertEqual(memory.u64(_AUTO + 64), _HOST_CODE)
        self.assertEqual(memory.read(_HOST_CODE, 4), words[0].to_bytes(4, "little"))
        self.assertGreaterEqual(memory.image[_AUTO + 14], 20)  # enough registers
        self.assertFalse(patcher.is_original())
        self.assertTrue(patcher.restore())
        self.assertEqual(bytes(memory.image), before)
        self.assertTrue(patcher.is_original())

    def test_a_bigger_stack_of_the_function_is_kept(self):
        memory, patcher = _hosted_world(stack=40)
        patcher.install([(5, 1, 1)])
        self.assertEqual(memory.image[_AUTO + 14], 40)

    def test_a_function_that_fits_is_patched_in_place(self):
        memory = _FlatMemory()
        memory.image[_AUTO + 64 : _AUTO + 72] = _AUTO_CODE.to_bytes(8, "little")
        auto = Proto(_AUTO, _AUTO_CODE, 177, _AUTO_K, 22, _CONSTS_0_52, 25)
        patcher = FormationPatcher(memory)
        patcher._pid, patcher._auto = 1, auto
        patcher._plan = make_plan(auto)
        patcher._donors = {"tid": b"\x01" * 16, "AddUnitToGrid": b"\x02" * 16}
        patcher._record_pristine({})
        patcher.install([(5, 1, 1)])
        self.assertEqual(memory.u64(_AUTO + 64), _AUTO_CODE)  # pointer untouched
        self.assertTrue(looks_patched(patcher._current_code()))
        patcher.restore()
        self.assertTrue(patcher.is_original())


def _slots(patcher: FormationPatcher) -> tuple[int, int, int, int]:
    plan = patcher._plan
    return plan.k_clear, plan.k_pets, *plan.slots


class FindFunctionTests(unittest.TestCase):
    """A method that the game moved to a parent class is still found."""

    def _lua(self, tables):
        lua = LuaMemory(unittest.mock.MagicMock())
        lua.table = lambda address, arrays=True: tables[address]
        return lua

    def test_finds_methods_of_the_parent_class(self):
        fn = {"type": 6, "tag": 70, "address": 99}
        parent = {"type": 5, "address": 2}
        module = {"AutoLineup": {"type": 6, "address": 1}, "super": parent}
        lua = self._lua({2: {"GetAutoPetList": fn}})
        self.assertEqual(lua.find_function(module, "GetAutoPetList"), fn)
        self.assertIsNone(lua.find_function(module, "Nope"))

    def test_a_parent_loop_does_not_hang(self):
        loop = {"type": 5, "address": 2}
        lua = self._lua({2: {"super": loop}})
        self.assertIsNone(lua.find_function({"super": loop}, "Nope"))


class GameVersionTests(unittest.TestCase):
    def test_apk_version(self):
        self.assertEqual(parse_apk_version("    versionName=0.51.1\n"), "0.51.1")
        self.assertIsNone(parse_apk_version("nothing"))

    def test_the_newest_resource_update_wins(self):
        listing = (
            "CombineLpakCatalog.afkarena_v0.51.1.171352.bin\n"
            "CombineLpakCatalog.afkarena_v0.52.1.179122.bin\nafk.bin\n"
        )
        self.assertEqual(parse_resource_version(listing), ("0.52.1", "179122"))
        self.assertIsNone(parse_resource_version("afk.bin"))

    def test_the_resource_version_counts_before_the_apk_version(self):
        version = GameVersion("0.51.1", "0.52.1", "179122")
        self.assertEqual(version.name, "0.52.1")
        self.assertEqual(
            version.describe(), "0.52.1 (APK 0.51.1, bản tài nguyên 179122)"
        )
        self.assertFalse(GameVersion("0.53.0").verified)
        self.assertFalse(GameVersion().verified)

    def test_a_listed_version_counts_as_verified(self):
        for name in VERIFIED_VERSIONS:
            self.assertTrue(GameVersion(None, name, "1").verified)
            self.assertTrue(GameVersion(name).verified)
        self.assertIn("0.51.1", VERIFIED_VERSIONS)


class VersionMessageTests(unittest.TestCase):
    """The user is told which game version this is and what became of Quick Deploy."""

    def _deployer(self, version, install=None):
        deployer = QuickDeployer(
            lambda cmd: b"", lambda: None, read_deployed_count=lambda: 1
        )
        deployer._memory = unittest.mock.MagicMock()
        deployer._memory.attach.return_value = 7
        deployer._patcher = unittest.mock.MagicMock()
        if install:
            deployer._patcher.install.side_effect = install
        patch = unittest.mock.patch(_DETECT, return_value=version)
        patch.start()
        self.addCleanup(patch.stop)
        return deployer

    def test_a_verified_version_is_announced(self):
        deployer = self._deployer(GameVersion(VERIFIED_VERSIONS[-1]))
        with self.assertLogs(level="INFO") as logs:
            deployer.deploy(_UNITS)
        text = "\n".join(logs.output)
        self.assertIn(VERIFIED_VERSIONS[-1], text)
        self.assertIn("đã được kiểm chứng", text)
        self.assertNotIn("chưa được kiểm chứng", text)

    def test_an_unverified_version_is_still_tried_and_reported_when_it_works(self):
        deployer = self._deployer(GameVersion("0.60.0"))
        with self.assertLogs(level="INFO") as logs:
            deployer.deploy(_UNITS)
            deployer.deploy(_UNITS)
        text = "\n".join(logs.output)
        self.assertIn("chưa được kiểm chứng", text)
        self.assertIn("Vẫn thử", text)
        self.assertEqual(text.count("hoạt động với game phiên bản 0.60.0"), 1)
        self.assertEqual(deployer._patcher.install.call_count, 2)

    def test_an_unsupported_build_explains_itself_and_is_not_searched_again(self):
        deployer = self._deployer(
            GameVersion("0.60.0"),
            install=UnsupportedBuild("game không còn hàm AutoLineup"),
        )
        with self.assertLogs(level="INFO"):
            with self.assertRaises(UnsupportedBuild) as first:
                deployer.deploy(_UNITS)
        message = str(first.exception)
        self.assertIn("0.60.0", message)
        self.assertIn("AutoLineup", message)
        self.assertIn(VERIFIED_VERSIONS[-1], message)  # the verified versions
        with self.assertRaises(UnsupportedBuild):
            deployer.deploy(_UNITS)
        deployer._patcher.install.assert_called_once()  # no second memory search
        deployer._patcher.restore.assert_not_called()  # nothing was written

    def test_a_restarted_game_is_looked_at_again(self):
        deployer = self._deployer(GameVersion("0.60.0"), install=UnsupportedBuild("x"))
        with self.assertRaises(UnsupportedBuild):
            deployer.deploy(_UNITS)
        deployer._memory.attach.return_value = 8  # a new game process
        deployer._patcher.install.side_effect = None
        deployer.deploy(_UNITS)
        self.assertEqual(deployer._patcher.install.call_count, 2)


if __name__ == "__main__":
    unittest.main()
