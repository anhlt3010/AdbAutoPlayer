"""Shared fixtures of the Clash of Critters tests."""

import pytest
from adb_auto_player.games.clash_of_critters.tatari_api import TatariApi
from adb_auto_player.games.clash_of_critters.tatari_db import TatariDb


@pytest.fixture(scope="session")
def real_api(tmp_path_factory: pytest.TempPathFactory) -> TatariApi:
    """The live API with an empty cache; skips the test when it is unreachable."""
    api = TatariApi(tmp_path_factory.mktemp("coc_api"))
    try:
        api.db()
    except FileNotFoundError:
        pytest.skip("Tatari API not reachable")
    return api


@pytest.fixture(scope="session")
def real_db(real_api: TatariApi) -> TatariDb:
    """The tatari database (with sprites) downloaded from the live API."""
    return real_api.db()
