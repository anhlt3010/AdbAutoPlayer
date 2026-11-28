"""Client of the Tatari Formations API, with a cache on disk.

Formations (story stages and Võ Đường), the tatari database and its sprites come
from the public API (see ``api/openapi.yaml``). Every answer is cached in a folder
of the app config dir: a fresh file is used without asking the server, and when the
server cannot be reached the older file is used, so a run does not stop offline.
"""

import json
import logging
import os
import urllib.error
import urllib.request
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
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
_FRESH_SECONDS = 6 * 3600
_TIMEOUT_SECONDS = 15
_IMAGE_WORKERS = 8
_NOT_FOUND = 404

# Returns the body, or None when the server answers 404; raises OSError otherwise.
Fetch = Callable[[str], bytes | None]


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


def _age_seconds(path: Path) -> float:
    return datetime.now().timestamp() - path.stat().st_mtime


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
        fresh_seconds: float = _FRESH_SECONDS,
    ) -> None:
        """Set up the client.

        Args:
            cache_dir: Folder that holds the cached answers and sprites.
            base_url: Server address; defaults to ``COC_API_URL`` or the public one.
            fetch: Downloads a URL (replaced in tests).
            fresh_seconds: How long a cached answer is used without asking again.
        """
        self._cache_dir = cache_dir
        url = base_url or os.environ.get(BASE_URL_ENV) or DEFAULT_BASE_URL
        self._base_url = url.rstrip("/")
        self._fetch = fetch
        self._fresh_seconds = fresh_seconds
        self._memo: dict[str, dict | None] = {}
        self._db: TatariDb | None = None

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
        if path in self._memo:
            return self._memo[path]
        file = self._cache_dir / _JSON_FOLDER / (path.replace("/", "__") + ".json")
        cached = self._read_cache(file)
        if cached is not None and _age_seconds(file) < self._fresh_seconds:
            self._memo[path] = cached
            return cached
        try:
            body = self._fetch(f"{self._base_url}/{path}")
            data = None if body is None else json.loads(body.decode("utf-8"))
        except (OSError, ValueError) as error:
            logging.warning(f"API {path} failed ({error!r}); using the cached copy.")
            self._memo[path] = cached
            return cached
        if not isinstance(data, dict):
            file.unlink(missing_ok=True)
            self._memo[path] = None
            return None
        _write(file, json.dumps(data).encode("utf-8"))
        self._memo[path] = data
        return data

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
def _api_for(cache_dir: Path) -> TatariApi:
    return TatariApi(cache_dir)


def get_api() -> TatariApi:
    """Return the API client of the current profile (one per config dir)."""
    return _api_for(SettingsLoader.get_app_config_dir() / CACHE_DIR_NAME)
