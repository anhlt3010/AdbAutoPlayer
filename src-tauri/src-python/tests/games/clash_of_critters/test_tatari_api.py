"""Tests for the Tatari API client and its disk cache."""

import json
from pathlib import Path

import pytest
from adb_auto_player.games.clash_of_critters.formation import StageId
from adb_auto_player.games.clash_of_critters import tatari_api
from adb_auto_player.games.clash_of_critters.tatari_api import (
    ApiKeyError,
    MEMO_SECONDS,
    Reply,
    TatariApi,
)

BASE = "https://api.test"
STAGE_DATA = {"stage": "5-7", "formations": []}
SPRITES = 2
TATARI_DATA = {
    "tataris": [
        {
            "tatari_id": "water-1",
            "type": "Water",
            "evolutions": [
                {
                    "stage": 1,
                    "normal": {"id": "water-1-1", "image": "images/water-1-1.png"},
                    "glitter": {"id": "water-1-1g", "image": "images/water-1-1g.png"},
                }
            ],
        }
    ]
}


class _Server:
    """A fake fetch that serves a dict of path -> body and counts the calls."""

    def __init__(self, routes: dict[str, bytes | None]) -> None:
        self.routes = routes
        self.calls: list[str] = []
        self.down = False

    def __call__(self, url: str) -> bytes | None:
        self.calls.append(url)
        if self.down:
            raise OSError("offline")
        return self.routes.get(url.removeprefix(BASE + "/"))

    def image_calls(self) -> list[str]:
        return [c for c in self.calls if "/images/" in c]


class _EtagServer:
    """A fake conditional fetch: one body per path, versioned by an ETag."""

    def __init__(self, path: str, data: dict, version: int = 1) -> None:
        self.path = path
        self.data = data
        self.version = version
        self.sent: list[str | None] = []
        self.down = False

    def __call__(self, url: str, etag: str | None) -> Reply:
        self.sent.append(etag)
        if self.down:
            raise OSError("offline")
        assert url == f"{BASE}/{self.path}"
        current = f'"v{self.version}"'
        if etag == current:
            return Reply(None, current, not_modified=True)
        return Reply(json.dumps(self.data).encode(), current)


def _api(tmp_path: Path, server: _Server) -> TatariApi:
    return TatariApi(tmp_path, base_url=BASE, fetch=server)


def _etag_api(tmp_path: Path, server: _EtagServer) -> TatariApi:
    return TatariApi(tmp_path, base_url=BASE, fetch_json=server)


def _stage_server() -> _Server:
    return _Server({"api/stages/5-7": json.dumps(STAGE_DATA).encode()})


def test_stage_is_fetched_and_memoised(tmp_path: Path) -> None:
    server = _stage_server()
    api = _api(tmp_path, server)
    assert api.stage(StageId(5, 7)) == STAGE_DATA
    assert api.stage(StageId(5, 7)) == STAGE_DATA
    assert len(server.calls) == 1


def test_a_long_running_process_asks_the_server_again(tmp_path: Path) -> None:
    now = [0.0]
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    api = TatariApi(tmp_path, base_url=BASE, fetch_json=server, clock=lambda: now[0])
    assert api.stage(StageId(5, 7)) == STAGE_DATA
    server.data = {"stage": "5-7", "formations": [{"units": []}]}
    server.version = 2
    now[0] = MEMO_SECONDS - 1
    assert api.stage(StageId(5, 7)) == STAGE_DATA  # still memoised
    assert server.sent == [None]
    now[0] = MEMO_SECONDS + 1
    assert api.stage(StageId(5, 7)) == server.data  # a formation added meanwhile
    assert server.sent == [None, '"v1"']
    now[0] = 2 * MEMO_SECONDS + 5
    assert api.stage(StageId(5, 7)) == server.data  # a 304 keeps it
    assert server.sent == [None, '"v1"', '"v2"']


def test_forgetting_the_memo_asks_the_server_at_once(tmp_path: Path) -> None:
    now = [0.0]
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    api = TatariApi(tmp_path, base_url=BASE, fetch_json=server, clock=lambda: now[0])
    assert api.stage(StageId(5, 7)) == STAGE_DATA
    server.data = {"stage": "5-7", "formations": [{"units": []}]}
    server.version = 2
    now[0] = 1.0  # far below MEMO_SECONDS
    assert api.stage(StageId(5, 7)) == STAGE_DATA  # still memoised
    api.forget_memo()
    assert api.stage(StageId(5, 7)) == server.data  # asked again, with the ETag
    assert server.sent == [None, '"v1"']


def test_a_new_process_asks_the_server_again(tmp_path: Path) -> None:
    _api(tmp_path, _stage_server()).stage(StageId(5, 7))
    changed = {"stage": "5-7", "formations": [{"units": []}]}
    second = _Server({"api/stages/5-7": json.dumps(changed).encode()})
    assert _api(tmp_path, second).stage(StageId(5, 7)) == changed
    assert len(second.calls) == 1


def test_the_etag_is_sent_and_a_304_keeps_the_cached_copy(tmp_path: Path) -> None:
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == STAGE_DATA
    server.data = {"stage": "never sent"}  # a 304 must not need the body
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == STAGE_DATA
    assert server.sent == [None, '"v1"']


def test_a_new_etag_replaces_the_cached_copy(tmp_path: Path) -> None:
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    _etag_api(tmp_path, server).stage(StageId(5, 7))
    server.data = {"stage": "5-7", "formations": [{"units": []}]}
    server.version = 2
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == server.data
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == server.data
    assert server.sent == [None, '"v1"', '"v2"']


def test_a_cached_copy_without_etag_is_fetched_without_one(tmp_path: Path) -> None:
    _api(tmp_path, _stage_server()).stage(StageId(5, 7))  # an old cache: no etag
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == STAGE_DATA
    assert server.sent == [None]


def test_the_cached_copy_is_used_when_the_etag_server_is_down(tmp_path: Path) -> None:
    server = _EtagServer("api/stages/5-7", STAGE_DATA)
    _etag_api(tmp_path, server).stage(StageId(5, 7))
    server.down = True
    assert _etag_api(tmp_path, server).stage(StageId(5, 7)) == STAGE_DATA


def test_stale_cache_is_used_when_the_server_is_down(tmp_path: Path) -> None:
    server = _stage_server()
    _api(tmp_path, server).stage(StageId(5, 7))
    server.down = True
    assert _api(tmp_path, server).stage(StageId(5, 7)) == STAGE_DATA


def test_offline_without_cache_is_none(tmp_path: Path) -> None:
    server = _Server({})
    server.down = True
    assert _api(tmp_path, server).stage(StageId(5, 7)) is None


def test_404_is_none_and_drops_the_stale_copy(tmp_path: Path) -> None:
    server = _stage_server()
    _api(tmp_path, server).stage(StageId(5, 7))
    server.routes.clear()
    assert _api(tmp_path, server).stage(StageId(5, 7)) is None
    server.down = True
    assert _api(tmp_path, server).stage(StageId(5, 7)) is None


def test_dojo_stage_path(tmp_path: Path) -> None:
    server = _Server({"api/dojo/grass/4-2": b'{"stage": "4-2"}'})
    result = _api(tmp_path, server).dojo_stage("grass", StageId(4, 2))
    assert result == {"stage": "4-2"}


def test_db_downloads_the_sprites_once(tmp_path: Path) -> None:
    server = _Server(
        {
            "api/tatari": json.dumps(TATARI_DATA).encode(),
            "images/water-1-1.png": b"png1",
            "images/water-1-1g.png": b"png2",
        }
    )
    sprite = _api(tmp_path, server).db().get("water-1-1g")
    assert sprite is not None
    assert sprite.image_path.read_bytes() == b"png2"
    assert len(server.image_calls()) == SPRITES
    _api(tmp_path, server).db()
    assert len(server.image_calls()) == SPRITES


def test_db_unavailable_raises(tmp_path: Path) -> None:
    server = _Server({})
    server.down = True
    with pytest.raises(FileNotFoundError):
        _api(tmp_path, server).db()


def test_a_sprite_path_outside_images_is_ignored(tmp_path: Path) -> None:
    data = json.loads(json.dumps(TATARI_DATA))
    data["tataris"][0]["evolutions"][0]["normal"]["image"] = "images/../evil.png"
    server = _Server({"api/tatari": json.dumps(data).encode()})
    _api(tmp_path, server).db()
    assert not any("evil" in call for call in server.calls)


def test_real_requests_need_an_api_key(tmp_path: Path) -> None:
    with pytest.raises(ApiKeyError):
        TatariApi(tmp_path, base_url=BASE).stage("1-1")


def test_real_requests_send_the_api_key(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[str] = []

    def fake(url: str, etag: str | None, api_key: str = "") -> Reply:
        seen.append(api_key)
        return Reply(json.dumps(STAGE_DATA).encode())

    monkeypatch.setattr(tatari_api, "http_get_conditional", fake)
    api = TatariApi(tmp_path, base_url=BASE, api_key=" lta-coc-x ")

    assert api.stage("1-1") == STAGE_DATA
    assert seen == ["lta-coc-x"]
