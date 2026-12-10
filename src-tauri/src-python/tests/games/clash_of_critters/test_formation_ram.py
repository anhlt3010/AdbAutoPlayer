import json
from pathlib import Path

import pytest
from adb_auto_player.games.clash_of_critters.formation_ram import (
    RawLineup,
    RawUnit,
    convert_lineup,
    read_raw_lineup,
    read_ram_formation,
)
from adb_auto_player.games.clash_of_critters.quick_formation.errors import (
    GameNotRunning,
    RootUnavailable,
    UnsupportedBuild,
)
from adb_auto_player.games.clash_of_critters.quick_formation.mapping import TatariMap
from adb_auto_player.games.clash_of_critters.tatari_db import Sprite, TatariDb

PREPARE = "BattlePrepare"
TID_WATER_13 = 61
TID_GRASS_4 = 18


@pytest.fixture
def tatari_map(tmp_path: Path) -> TatariMap:
    base = tmp_path / "tatari_to_tid.json"
    base.write_text(
        json.dumps({"water-13": TID_WATER_13, "grass-4": TID_GRASS_4}),
        encoding="utf-8",
    )
    return TatariMap(base_file=base, override_file=tmp_path / "override.json")


def _sprite(tatari_id: str, tier: int, glitter: bool = False) -> Sprite:
    suffix = "g" if glitter else ""
    return Sprite(
        evolution_id=f"{tatari_id}-{tier}{suffix}",
        tatari_id=tatari_id,
        element=tatari_id.split("-", maxsplit=1)[0],
        tier=tier,
        glitter=glitter,
        image_path=Path("missing.png"),
    )


@pytest.fixture
def db() -> TatariDb:
    return TatariDb(
        [
            _sprite("water-13", 2),
            _sprite("water-13", 2, glitter=True),
            _sprite("grass-4", 3),
        ]
    )


def _raw(units: list[RawUnit], **overrides) -> RawLineup:
    values = {
        "view_type": PREPARE,
        "stage_id": 2330,
        "stage_label": "30-10",
        "is_boss": True,
        "deploy_limit": 15,
        "units": units,
    }
    values.update(overrides)
    return RawLineup(**values)


def _unit(tid=TID_WATER_13, evo=2, shiny=False, level=570, x=1, y=3, camp=1):
    return RawUnit(
        camp=camp,
        tid=tid,
        evo_tid=evo,
        shiny=shiny,
        level=level,
        grid_x=x,
        grid_y=y,
    )


def test_cell_conversion(tatari_map, db):
    answer = convert_lineup(
        _raw([_unit(x=3, y=1), _unit(tid=TID_GRASS_4, evo=3, x=1, y=4)]),
        tatari_map,
        db,
    )

    cells = {(u.row, u.col) for u in answer.units}
    assert answer.status == "ok"
    assert cells == {(5, 3), (2, 1)}


def test_evolution_id_plain_and_glitter(tatari_map, db):
    plain = convert_lineup(_raw([_unit(shiny=False)]), tatari_map, db)
    glitter = convert_lineup(_raw([_unit(shiny=True)]), tatari_map, db)

    assert plain.units[0].evolution_id == "water-13-2"
    assert plain.units[0].glitter is False
    assert glitter.units[0].evolution_id == "water-13-2g"
    assert glitter.units[0].glitter is True
    assert plain.units[0].tatari_id == "water-13"
    assert plain.units[0].tier == 2


def test_enemy_unit_means_a_fight_is_running(tatari_map, db):
    answer = convert_lineup(
        _raw([_unit(x=1, y=3), _unit(camp=2, x=2, y=3)]), tatari_map, db
    )

    assert answer.status == "not_on_preparation"
    assert answer.units == []


def test_more_own_units_than_the_limit_means_a_fight_is_running(tatari_map, db):
    units = [_unit(x=1, y=3), _unit(x=2, y=3), _unit(x=3, y=3)]

    answer = convert_lineup(_raw(units, deploy_limit=2), tatari_map, db)

    assert answer.status == "not_on_preparation"


def test_unmapped_tid(tatari_map, db):
    answer = convert_lineup(_raw([_unit(tid=999)]), tatari_map, db)

    assert answer.status == "unmapped_unit"
    assert answer.units == []
    assert "999" in (answer.message or "")


def test_unknown_evolution(tatari_map, db):
    answer = convert_lineup(_raw([_unit(evo=4)]), tatari_map, db)

    assert answer.status == "unmapped_unit"
    assert answer.units == []


@pytest.mark.parametrize("view_type", [None, "Main", "BattleResult"])
def test_not_on_preparation(tatari_map, db, view_type):
    answer = convert_lineup(_raw([_unit()], view_type=view_type), tatari_map, db)

    assert answer.status == "not_on_preparation"
    assert answer.units == []


@pytest.mark.parametrize("label", ["X-1", None, "30", "30-10b"])
def test_bad_stage_label(tatari_map, db, label):
    answer = convert_lineup(_raw([_unit()], stage_label=label), tatari_map, db)

    assert answer.status == "unsupported_stage"
    assert answer.units == []


def test_empty_field(tatari_map, db):
    answer = convert_lineup(_raw([]), tatari_map, db)

    assert answer.status == "empty_field"


def test_level_is_max_and_boss_flag(tatari_map, db):
    answer = convert_lineup(
        _raw([_unit(level=570, x=1, y=3), _unit(level=573, x=2, y=3)]),
        tatari_map,
        db,
    )

    assert answer.level == 573
    assert answer.is_boss is True
    assert answer.deploy_limit == 15
    assert answer.stage == "30-10"
    assert answer.stage_id == 2330


def test_duplicate_tatari_is_kept(tatari_map, db):
    answer = convert_lineup(_raw([_unit(x=1, y=3), _unit(x=2, y=3)]), tatari_map, db)

    assert answer.status == "ok"
    assert len(answer.units) == 2


class FakeLua:
    """Serves nested Lua tables by address, like ``LuaState.table``."""

    def __init__(self, tables: dict[int, dict], globals_addr: int = 1) -> None:
        self.tables = tables
        self.globals_addr = globals_addr

    def table(self, address: int, arrays: bool = True) -> dict:
        return self.tables[address]


def _ref(address: int) -> dict:
    return {"type": 5, "address": address}


def _lua_graph(with_units: bool = True, view_type: str = PREPARE) -> FakeLua:
    unit_tables = {
        100: {
            "camp": 1,
            "tid": TID_WATER_13,
            "level": 570,
            "petData": _ref(101),
            "ai": _ref(102),
        },
        101: {"evoTID": 2, "showShiny": True},
        102: {"gridX": 3, "gridY": 1},
    }
    battle_unit_system = {"unitList": _ref(50)} if with_units else {}
    tables = {
        1: {"ed": _ref(2), "config": _ref(3)},
        2: {
            "StageBattleController": _ref(4),
            "StageController": _ref(5),
        },
        3: {"StageTable": _ref(6)},
        4: {
            "params": _ref(7),
            "waveConfig": _ref(8),
            "battleUnitSystem": _ref(9),
        },
        5: {"stageModel": _ref(10)},
        6: {2330: _ref(11)},
        7: {"viewType": view_type, "stageID": 2330},
        8: {"CanDeployNum": 15},
        9: battle_unit_system,
        10: {"_stageID": 2330},
        11: {1: 2330, 2: 30, 3: 2330, 4: "30-10", 6: True},
        50: {1: _ref(100)},
        **unit_tables,
    }
    return FakeLua(tables)


def test_read_raw_lineup_with_fake_lua():
    raw = read_raw_lineup(_lua_graph())

    assert raw.view_type == PREPARE
    assert raw.stage_id == 2330
    assert raw.stage_label == "30-10"
    assert raw.is_boss is True
    assert raw.deploy_limit == 15
    assert raw.units == [
        RawUnit(
            camp=1,
            tid=TID_WATER_13,
            evo_tid=2,
            shiny=True,
            level=570,
            grid_x=3,
            grid_y=1,
        )
    ]


def test_read_raw_lineup_missing_unit_list_is_empty():
    raw = read_raw_lineup(_lua_graph(with_units=False))

    assert raw.view_type == PREPARE
    assert raw.units == []


def test_read_raw_lineup_skips_units_off_the_preparation_screen():
    raw = read_raw_lineup(_lua_graph(view_type="Main"))

    assert raw.view_type == "Main"
    assert raw.units == []


class FakeApi:
    def __init__(self, db: TatariDb) -> None:
        self._db = db

    def db(self) -> TatariDb:
        return self._db


def test_read_ram_formation_ok_without_sprite_file(tatari_map, db):
    graph = _lua_graph()

    answer = read_ram_formation(
        make_lua=lambda: graph, api=FakeApi(db), tatari_map=tatari_map
    )

    assert answer.status == "ok"
    assert [u.evolution_id for u in answer.units] == ["water-13-2g"]
    assert answer.sprites == {}


@pytest.mark.parametrize(
    ("error", "status"),
    [
        (GameNotRunning("x"), "game_not_running"),
        (RootUnavailable("x"), "no_root"),
        (UnsupportedBuild("x"), "unsupported"),
        (RuntimeError("boom"), "error"),
    ],
)
def test_read_ram_formation_maps_errors(tatari_map, db, error, status):
    def make_lua():
        raise error

    answer = read_ram_formation(
        make_lua=make_lua, api=FakeApi(db), tatari_map=tatari_map
    )

    assert answer.status == status
    assert answer.units == []


def test_undecodable_unit_is_not_a_partial_board(tatari_map, db):
    answer = convert_lineup(_raw([_unit()], undecoded_units=1), tatari_map, db)

    assert answer.status == "error"
    assert answer.units == []
    assert "1" in (answer.message or "")


def test_foreign_unit_without_pet_data_means_a_fight(tatari_map, db):
    answer = convert_lineup(_raw([_unit()], foreign_units=1), tatari_map, db)

    assert answer.status == "not_on_preparation"
    assert answer.units == []


def test_read_raw_lineup_counts_undecodable_and_foreign_units():
    graph = _lua_graph()
    # 51: own unit without its ``ai`` table; 52: enemy that has no pet data at all.
    graph.tables[50] = {1: _ref(100), 2: _ref(51), 3: _ref(52)}
    graph.tables[51] = {
        "camp": 1,
        "tid": TID_WATER_13,
        "level": 570,
        "petData": _ref(101),
    }
    graph.tables[52] = {"camp": 2, "tid": 5}

    raw = read_raw_lineup(graph)

    assert len(raw.units) == 1
    assert raw.undecoded_units == 1
    assert raw.foreign_units == 1


def test_read_raw_lineup_takes_the_stage_from_the_battle_params():
    graph = _lua_graph()
    graph.tables[10] = {"_stageID": 2331}  # the progress is one stage ahead
    graph.tables[6][2331] = _ref(12)
    graph.tables[12] = {1: 2331, 4: "30-11", 6: False}

    raw = read_raw_lineup(graph)

    assert raw.stage_id == 2330
    assert raw.stage_label == "30-10"


def test_read_raw_lineup_without_a_battle_stage_id_has_no_label():
    graph = _lua_graph()
    graph.tables[7] = {"viewType": PREPARE}

    raw = read_raw_lineup(graph)

    assert raw.stage_id is None
    assert raw.stage_label is None
