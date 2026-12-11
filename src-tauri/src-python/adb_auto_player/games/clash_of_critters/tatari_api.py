"""Client of the Tatari Formations API, with a cache on disk.

Formations (story stages and Võ Đường), the tatari database and its sprites come
from the public API (see ``api/openapi.yaml``). Every answer is cached in a folder
of the app config dir together with its ``ETag``. Each JSON answer is asked again
with ``If-None-Match`` when the process first needs it and then again once its
in-memory copy is older than ``MEMO_SECONDS``: a ``304`` keeps the cached file
(cheap), a ``200`` replaces it, so a formation added to the server is seen within
that time, also by a run or an app window that has been open for hours.
When the server cannot be reached the older file is used, so a run does not stop
offline.
"""

import json
import logging
import os
import time
import tomllib
import urllib.error
import urllib.request
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import cache
from pathlib import Path

from adb_auto_player.file_loader import SettingsLoader
from adb_auto_player.games.clash_of_critters.tatari_db import TatariDb

DEFAULT_BASE_URL = "https://coc.lta90.site"
BASE_URL_ENV = "COC_API_URL"
CACHE_DIR_NAME = "clash_of_critters_api"
_DB_FOLDER = "tatari_db"
_DB_FILE = "tatari_db.json"
_JSON_FOLDER = "json"
_IMAGE_PREFIX = "images/"
_TIMEOUT_SECONDS = 15
_IMAGE_WORKERS = 8
_NOT_FOUND = 404
_NOT_MODIFIED = 304
_ETAG_SUFFIX = ".etag"
_APP_SETTINGS_FILE = "App.toml"
MEMO_SECONDS = 30.0

# Returns the body, or None when the server answers 404; raises OSError otherwise.
Fetch = Callable[[str], bytes | None]


class ApiKeyError(RuntimeError):
    """The API key is not set in the App settings."""


@dataclass(frozen=True)
class Reply:
    """Answer of a conditional request.

    Attributes:
        body: The body; None for a 404 and for a 304.
        etag: The ``ETag`` of the body (None when the server sent none).
        not_modified: The server answered 304: the copy with the sent ETag is current.
    """

    body: bytes | None
    etag: str | None = None
    not_modified: bool = False


# Reads a URL, sending the ETag of the cached copy (or None); raises OSError.
ConditionalFetch = Callable[[str, str | None], Reply]


def http_get(url: str) -> bytes | None:
    """Download a URL.

    Args:
        url: The address to read.

    Returns:
        The body, or None when the server answers 404.

    Raises:
        OSError: The server cannot be reached or answers an error.
    """
    request = urllib.request.Request(url, headers={"User-Agent": "AdbAutoPlayer"})
    try:
        with urllib.request.urlopen(request, timeout=_TIMEOUT_SECONDS) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        if error.code == _NOT_FOUND:
            return None
        raise OSError(f"{url}: HTTP {error.code}") from error
    except urllib.error.URLError as error:
        raise OSError(f"{url}: {error.reason}") from error


def http_get_conditional(url: str, etag: str | None = None, api_key: str = "") -> Reply:
    """Download a URL, asking the server to skip the body if the ETag is current.

    Args:
        url: The address to read.
        etag: The ETag of the copy already held, if any.
        api_key: Sent as ``Authorization: Bearer`` (the API needs it for /api/*).

    Returns:
        The reply: a body with its ETag, ``not_modified``, or no body (404).

    Raises:
        OSError: The server cannot be reached or answers an error.
    """
    headers = {"User-Agent": "AdbAutoPlayer"}
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"
    if etag:
        headers["If-None-Match"] = etag
    request = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=_TIMEOUT_SECONDS) as response:
            return Reply(response.read(), response.headers.get("ETag"))
    except urllib.error.HTTPError as error:
        if error.code == _NOT_MODIFIED:
            return Reply(None, etag, not_modified=True)
        if error.code == _NOT_FOUND:
            return Reply(None)
        raise OSError(f"{url}: HTTP {error.code}") from error
    except urllib.error.URLError as error:
        raise OSError(f"{url}: {error.reason}") from error


def _write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_name(path.name + ".part")
    temp.write_bytes(data)
    temp.replace(path)


class TatariApi:
    """Reads the API and keeps what it read in ``cache_dir``."""

    def __init__(
        self,
        cache_dir: Path,
        base_url: str | None = None,
        fetch: Fetch = http_get,
        fetch_json: ConditionalFetch | None = None,
        clock: Callable[[], float] = time.monotonic,
        api_key: str = "",
    ) -> None:
        """Set up the client.

        Args:
            cache_dir: Folder that holds the cached answers and sprites.
            base_url: Server address; defaults to ``COC_API_URL`` or the public one.
            fetch: Downloads a URL, used for the sprites (replaced in tests).
            fetch_json: Reads a JSON answer with its ETag. By default the real
                conditional request, or, when ``fetch`` is replaced, a wrapper of
                ``fetch`` that knows no ETag.
            clock: Seconds counter that ages the in-memory copies (replaced in
                tests).
            api_key: Key of the user (App settings > API Key). Required by the
                real requests: without it they raise ``ApiKeyError``.
        """
        self._cache_dir = cache_dir
        url = base_url or os.environ.get(BASE_URL_ENV) or DEFAULT_BASE_URL
        self._base_url = url.rstrip("/")
        self._fetch = fetch
        if fetch_json is not None:
            self._fetch_json = fetch_json
        elif fetch is http_get:
            self._fetch_json = self._authorized_fetch
        else:
            self._fetch_json = lambda url, _etag: Reply(fetch(url))
        self._clock = clock
        self._api_key = api_key.strip()
        self._memo: dict[str, tuple[float, dict | None]] = {}
        self._db: TatariDb | None = None

    def _authorized_fetch(self, url: str, etag: str | None) -> Reply:
        if not self._api_key:
            raise ApiKeyError(
                "API key is empty: enter it in Settings > API Key (App settings)."
            )
        return http_get_conditional(url, etag, self._api_key)

    @property
    def db_root(self) -> Path:
        """Folder of the cached tatari database (json and ``images/``)."""
        return self._cache_dir / _DB_FOLDER

    def stage(self, stage: object) -> dict | None:
        """Return the file of a story stage (None if it has no data)."""
        return self._json(f"api/stages/{stage}")

    def dojo_stage(self, element: str, stage: object) -> dict | None:
        """Return the file of a Võ Đường stage (None if it has no data)."""
        return self._json(f"api/dojo/{element}/{stage}")

    def forget_memo(self) -> None:
        """Drop the in-memory answers so the next read asks the server again.

        The ETag still travels with the request: a 304 keeps the cached file, a
        200 replaces it.
        """
        self._memo.clear()

    def db(self) -> TatariDb:
        """Return the tatari database, downloading missing sprites once.

        Raises:
            FileNotFoundError: The database is neither reachable nor cached.
        """
        if self._db is not None:
            return self._db
        data = self._json("api/tatari")
        if data is None:
            raise FileNotFoundError("The tatari database is not available.")
        root = self.db_root
        _write(root / _DB_FILE, json.dumps(data).encode("utf-8"))
        self._download_images(root, data)
        self._db = TatariDb.load(root)
        return self._db

    def _json(self, path: str) -> dict | None:
        memo = self._memo.get(path)
        if memo is not None and self._clock() - memo[0] < MEMO_SECONDS:
            return memo[1]
        file = self._cache_dir / _JSON_FOLDER / (path.replace("/", "__") + ".json")
        etag_file = file.with_name(file.name + _ETAG_SUFFIX)
        cached = self._read_cache(file)
        etag = self._read_etag(etag_file) if cached is not None else None
        try:
            reply = self._fetch_json(f"{self._base_url}/{path}", etag)
            if reply.not_modified and cached is not None:
                self._remember(path, cached)
                return cached
            body = reply.body
            data = None if body is None else json.loads(body.decode("utf-8"))
        except (OSError, ValueError) as error:
            logging.warning(f"API {path} failed ({error!r}); using the cached copy.")
            self._remember(path, cached)
            return cached
        if not isinstance(data, dict):
            file.unlink(missing_ok=True)
            etag_file.unlink(missing_ok=True)
            self._remember(path, None)
            return None
        _write(file, json.dumps(data).encode("utf-8"))
        if reply.etag:
            _write(etag_file, reply.etag.encode("utf-8"))
        else:
            etag_file.unlink(missing_ok=True)
        self._remember(path, data)
        return data

    def _remember(self, path: str, data: dict | None) -> None:
        self._memo[path] = (self._clock(), data)

    @staticmethod
    def _read_etag(file: Path) -> str | None:
        try:
            return file.read_text(encoding="utf-8").strip() or None
        except OSError:
            return None

    @staticmethod
    def _read_cache(file: Path) -> dict | None:
        try:
            data = json.loads(file.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return data if isinstance(data, dict) else None

    def _download_images(self, root: Path, data: dict) -> None:
        missing = [name for name in _image_names(data) if not (root / name).exists()]
        if not missing:
            return

        def download(name: str) -> None:
            try:
                body = self._fetch(f"{self._base_url}/{name}")
            except OSError as error:
                logging.warning(f"Sprite {name} not downloaded: {error!r}")
                return
            if body:
                _write(root / name, body)

        with ThreadPoolExecutor(max_workers=_IMAGE_WORKERS) as pool:
            list(pool.map(download, missing))


def _image_names(data: dict) -> list[str]:
    """List the sprite paths (``images/<file>.png``) of a tatari database."""
    names: list[str] = []
    for tatari in data.get("tataris", []):
        for evolution in tatari.get("evolutions", []):
            for key in ("normal", "glitter"):
                entry = evolution.get(key)
                name = entry.get("image") if isinstance(entry, dict) else None
                if (
                    isinstance(name, str)
                    and name.startswith(_IMAGE_PREFIX)
                    and Path(name).name == name[len(_IMAGE_PREFIX) :]
                ):
                    names.append(name)
    return names


@cache
def _api_for(cache_dir: Path, api_key: str) -> TatariApi:
    return TatariApi(cache_dir, api_key=api_key)


def _read_api_key() -> str:
    """Read ``[api] api_key`` of ``App.toml`` ("" when missing or unreadable)."""
    path = SettingsLoader.get_app_config_dir().parent / _APP_SETTINGS_FILE
    try:
        with path.open("rb") as file:
            key = tomllib.load(file).get("api", {}).get("api_key", "")
    except (OSError, ValueError):
        return ""
    return key if isinstance(key, str) else ""


def get_api() -> TatariApi:
    """Return the API client of the current profile (one per config dir)."""
    return _api_for(
        SettingsLoader.get_app_config_dir() / CACHE_DIR_NAME, _read_api_key()
    )
