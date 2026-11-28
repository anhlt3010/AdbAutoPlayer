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
