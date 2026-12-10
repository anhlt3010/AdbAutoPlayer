from adb_auto_player.games.clash_of_critters.settings import Settings


def test_password_defaults_to_empty():
    assert Settings().formation_server.password == ""


def test_password_loads_from_toml(tmp_path):
    path = tmp_path / "ClashOfCritters.toml"
    path.write_text('[formation_server]\npassword = "abc"\n', encoding="utf-8")

    assert Settings.from_toml(path).formation_server.password == "abc"
