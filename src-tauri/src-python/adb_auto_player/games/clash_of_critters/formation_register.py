"""Clash of Critters: register a formation on the formations server.

The server (``tataformations``) needs a login (``POST /api/login``, cookie
``tata_session``) before ``POST /api/stages/<stage>/formations``. The password comes
from the profile settings and never appears in a message, a log line or a URL.
"""

import json
import logging
import os
import re
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from adb_auto_player.games.clash_of_critters.settings import Settings
from adb_auto_player.games.clash_of_critters.tatari_api import (
    BASE_URL_ENV,
    DEFAULT_BASE_URL,
)
from pydantic import BaseModel

RegisterStatus = Literal[
    "added",
    "duplicate",
    "no_password",
    "wrong_password",
    "locked",
    "rejected",
    "unreachable",
    "error",
]

_TIMEOUT_SECONDS = 15
_FIELD_SIZE = 5
_STAGE = re.compile(r"\d+-\d+")
_SETTINGS_FILE = "ClashOfCritters.toml"
_COOKIE_NAME = "tata_session"
_HTTP_OK = 200
_HTTP_BAD_REQUEST = 400
_HTTP_UNAUTHORIZED = 401
_HTTP_UNPROCESSABLE = 422
_HTTP_LOCKED = 429


class RegisterUnit(BaseModel):
    """One cell of the formation to register."""

    row: int
    col: int
    evolution_id: str


class RegisterResponse(BaseModel):
    """Answer of the register command."""

    status: RegisterStatus
    message: str | None = None


@dataclass(frozen=True)
class HttpReply:
    """Answer of one request.

    Attributes:
        status: HTTP status code.
        body: The JSON object of the body (empty when it is not one).
        cookie: The ``tata_session=<token>`` pair the server set, if any.
    """

    status: int
    body: dict
    cookie: str | None = None


# Sends a JSON POST (url, payload, cookie to send); raises OSError when unreachable.
Transport = Callable[[str, dict, str | None], HttpReply]


def _session_cookie(headers) -> str | None:
    for header in headers.get_all("Set-Cookie") or []:
        pair = header.split(";")[0].strip()
        if pair.startswith(f"{_COOKIE_NAME}="):
            return pair
    return None


def _reply(status: int, raw: bytes, headers) -> HttpReply:
    try:
        body = json.loads(raw.decode("utf-8") or "{}")
    except ValueError:
        body = {}
    return HttpReply(
        status, body if isinstance(body, dict) else {}, _session_cookie(headers)
    )


def urllib_transport(url: str, payload: dict, cookie: str | None) -> HttpReply:
    """Send a JSON POST with ``urllib``.

    Args:
        url: The address to post to.
        payload: The JSON body.
        cookie: The ``Cookie`` header to send, if any.

    Returns:
        The reply; HTTP errors are replies too.

    Raises:
        OSError: The server cannot be reached.
    """
    headers = {"User-Agent": "AdbAutoPlayer", "Content-Type": "application/json"}
    if cookie:
        headers["Cookie"] = cookie
    request = urllib.request.Request(
        url, data=json.dumps(payload).encode("utf-8"), headers=headers, method="POST"
    )
    try:
        with urllib.request.urlopen(request, timeout=_TIMEOUT_SECONDS) as response:
            return _reply(response.status, response.read(), response.headers)
    except urllib.error.HTTPError as error:
        return _reply(error.code, error.read(), error.headers)
    except urllib.error.URLError as error:
        raise OSError(f"{url}: {error.reason}") from error


def load_server_password(settings_dir: Path) -> str:
    """Read the formations server password of a profile.

    Args:
        settings_dir: The settings folder of the profile.

    Returns:
        The password; empty when the file or the setting is missing.
    """
    return Settings.from_toml(settings_dir / _SETTINGS_FILE).formation_server.password


def _problem(stage: str, units: list[RegisterUnit]) -> str | None:
    """Why the formation must not be sent, or None."""
    if not _STAGE.fullmatch(stage):
        return f"bad stage {stage!r}"
    if not units:
        return "empty board"
    cells: set[tuple[int, int]] = set()
    tatari: set[str] = set()
    for unit in units:
        if not (1 <= unit.row <= _FIELD_SIZE and 1 <= unit.col <= _FIELD_SIZE):
            return f"bad cell {unit.row},{unit.col}"
        if (unit.row, unit.col) in cells:
            return f"duplicate cell {unit.row},{unit.col}"
        cells.add((unit.row, unit.col))
        species = unit.evolution_id.rsplit("-", 1)[0]
        if species in tatari:
            return f"duplicate tatari_id {species!r}"
        tatari.add(species)
    return None


def _scrub(text: str, password: str) -> str:
    return text.replace(password, "***") if password else text


def register_formation(
    stage: str,
    units: list[RegisterUnit],
    level: int | None,
    password: str,
    base_url: str | None = None,
    transport: Transport = urllib_transport,
) -> RegisterResponse:
    """Log in and register a formation for one stage.

    Args:
        stage: The stage label, such as ``"30-10"``.
        units: The cells of the formation.
        level: The formation level (None to leave it out).
        password: The server password; empty sends nothing.
        base_url: Server address; defaults to ``COC_API_URL`` or the public one.
        transport: Sends the requests (replaced in tests).

    Returns:
        A status; ``added`` or ``duplicate`` when the server accepted the request.
    """
    if not password:
        return RegisterResponse(status="no_password")
    problem = _problem(stage, units)
    if problem is not None:
        return RegisterResponse(status="rejected", message=problem)
    root = (base_url or os.environ.get(BASE_URL_ENV) or DEFAULT_BASE_URL).rstrip("/")
    try:
        login = transport(f"{root}/api/login", {"password": password}, None)
        if login.status == _HTTP_LOCKED:
            return RegisterResponse(status="locked", message="too many attempts")
        if login.status != _HTTP_OK or not login.cookie:
            status = "wrong_password" if login.status == _HTTP_UNAUTHORIZED else "error"
            return RegisterResponse(status=status, message=f"HTTP {login.status}")
        payload = {"units": [unit.model_dump() for unit in units], "level": level}
        reply = transport(
            f"{root}/api/stages/{stage}/formations", payload, login.cookie
        )
    except OSError as error:
        logging.warning("The formations server is not reachable.")
        return RegisterResponse(
            status="unreachable", message=_scrub(str(error), password)
        )
    return _answer(stage, reply, password)


def _answer(stage: str, reply: HttpReply, password: str) -> RegisterResponse:
    reason = _scrub(str(reply.body.get("error", "")), password)
    if reply.status == _HTTP_OK:
        results = reply.body.get("results")
        result = results.get(stage) if isinstance(results, dict) else None
        if result in ("added", "duplicate"):
            return RegisterResponse(status=result)
        return RegisterResponse(status="error", message="unexpected answer")
    if reply.status in (_HTTP_BAD_REQUEST, _HTTP_UNPROCESSABLE):
        return RegisterResponse(status="rejected", message=reason)
    if reply.status == _HTTP_UNAUTHORIZED:
        return RegisterResponse(status="wrong_password")
    return RegisterResponse(status="error", message=f"HTTP {reply.status} {reason}")
