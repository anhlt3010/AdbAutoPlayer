"""Shared fixtures of the Clash of Critters tests."""

import os

import pytest
from adb_auto_player.games.clash_of_critters.tatari_api import ApiKeyError, TatariApi
from adb_auto_player.games.clash_of_critters.tatari_db import TatariDb


@pytest.fixture(scope="session")
def real_api(tmp_path_factory: pytest.TempPathFactory) -> TatariApi:
    """The live API (key in env COC_API_KEY); skips when unreachable or no key."""
    api = TatariApi(
        tmp_path_factory.mktemp("coc_api"), api_key=os.environ.get("COC_API_KEY", "")
    )
    try:
        api.db()
    except (FileNotFoundError, ApiKeyError):
        pytest.skip("Tatari API not reachable or COC_API_KEY not set")
    return api


@pytest.fixture(scope="session")
def real_db(real_api: TatariApi) -> TatariDb:
    """The tatari database (with sprites) downloaded from the live API."""
    return real_api.db()
