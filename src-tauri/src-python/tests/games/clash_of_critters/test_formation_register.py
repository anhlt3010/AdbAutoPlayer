import http.server
import json
import logging
import threading
from typing import ClassVar

import pytest
from adb_auto_player.games.clash_of_critters.formation_register import (
    HttpReply,
    RegisterUnit,
    load_server_password,
    register_formation,
    urllib_transport,
)

BASE = "http://127.0.0.1:8000"
LOGIN_URL = f"{BASE}/api/login"
POST_URL = f"{BASE}/api/stages/30-10/formations"
COOKIE = "tata_session=TOKEN"
OK_LOGIN = HttpReply(200, {"ok": True}, COOKIE)
UNITS = [
    RegisterUnit(row=1, col=2, evolution_id="grass-4-3"),
    RegisterUnit(row=2, col=2, evolution_id="water-13-2g"),
]


class FakeTransport:
    """Answers by URL and remembers every call."""

    def __init__(self, replies: dict[str, HttpReply | Exception]) -> None:
        self.replies = replies
        self.calls: list[tuple[str, dict, str | None]] = []

    def __call__(self, url: str, payload: dict, cookie: str | None) -> HttpReply:
        self.calls.append((url, payload, cookie))
        reply = self.replies[url]
        if isinstance(reply, Exception):
            raise reply
        return reply


def _register(transport, units=UNITS, level=570, password="pw", stage="30-10"):
    return register_formation(
        stage, units, level, password, base_url=BASE, transport=transport
    )


def test_empty_password_sends_nothing():
    transport = FakeTransport({})

    answer = _register(transport, password="")

    assert answer.status == "no_password"
    assert transport.calls == []


def test_login_then_post_with_cookie():
    transport = FakeTransport(
        {
            LOGIN_URL: OK_LOGIN,
            POST_URL: HttpReply(200, {"results": {"30-10": "added"}}, None),
        }
    )

    answer = _register(transport)

    assert answer.status == "added"
    assert transport.calls[0] == (LOGIN_URL, {"password": "pw"}, None)
    assert transport.calls[1] == (
        POST_URL,
        {
            "units": [
                {"row": 1, "col": 2, "evolution_id": "grass-4-3"},
                {"row": 2, "col": 2, "evolution_id": "water-13-2g"},
            ],
            "level": 570,
        },
        COOKIE,
    )


def test_duplicate():
    transport = FakeTransport(
        {
            LOGIN_URL: OK_LOGIN,
            POST_URL: HttpReply(200, {"results": {"30-10": "duplicate"}}, None),
        }
    )

    assert _register(transport).status == "duplicate"


def test_wrong_password():
    transport = FakeTransport(
        {LOGIN_URL: HttpReply(401, {"error": "wrong password"}, None)}
    )

    answer = _register(transport)

    assert answer.status == "wrong_password"
    assert len(transport.calls) == 1


def test_locked():
    transport = FakeTransport({LOGIN_URL: HttpReply(429, {"error": "too many"}, None)})

    assert _register(transport).status == "locked"


def test_rejected_with_reason():
    reason = "duplicate tatari_id 'grass-4' at r1c2, r2c2"
    transport = FakeTransport(
        {LOGIN_URL: OK_LOGIN, POST_URL: HttpReply(422, {"error": reason}, None)}
    )

    answer = _register(transport)

    assert answer.status == "rejected"
    assert reason in (answer.message or "")


def test_unreachable():
    transport = FakeTransport({LOGIN_URL: OSError("boom")})

    answer = _register(transport)

    assert answer.status == "unreachable"


def test_unreachable_on_post():
    transport = FakeTransport({LOGIN_URL: OK_LOGIN, POST_URL: OSError("boom")})

    assert _register(transport).status == "unreachable"


def test_server_error_is_error():
    transport = FakeTransport(
        {
            LOGIN_URL: OK_LOGIN,
            POST_URL: HttpReply(500, {"error": "internal error"}, None),
        }
    )

    assert _register(transport).status == "error"


@pytest.mark.parametrize(
    ("units", "stage"),
    [
        (
            [
                RegisterUnit(row=1, col=1, evolution_id="a-1-1"),
                RegisterUnit(row=1, col=1, evolution_id="b-2-1"),
            ],
            "30-10",
        ),
        ([RegisterUnit(row=6, col=1, evolution_id="a-1-1")], "30-10"),
        ([RegisterUnit(row=1, col=0, evolution_id="a-1-1")], "30-10"),
        ([], "30-10"),
        (
            [
                RegisterUnit(row=1, col=2, evolution_id="grass-4-3"),
                RegisterUnit(row=2, col=2, evolution_id="grass-4-4"),
            ],
            "30-10",
        ),
        ([RegisterUnit(row=1, col=1, evolution_id="a-1-1")], "x"),
        ([RegisterUnit(row=1, col=1, evolution_id="a-1-1")], "30-10b"),
    ],
)
def test_local_validation_rejects_without_calls(units, stage):
    transport = FakeTransport({})

    answer = _register(transport, units=units, stage=stage)

    assert answer.status == "rejected"
    assert transport.calls == []


def test_password_never_in_message_or_log(caplog):
    caplog.set_level(logging.DEBUG)
    secret = "s3cret"
    wrong = FakeTransport({LOGIN_URL: HttpReply(401, {"error": f"bad {secret}"}, None)})
    down = FakeTransport({LOGIN_URL: OSError(f"cannot reach with {secret}")})

    answers = [_register(wrong, password=secret), _register(down, password=secret)]

    assert all(secret not in (a.message or "") for a in answers)
    assert secret not in caplog.text


def test_base_url_from_env(monkeypatch):
    monkeypatch.setenv("COC_API_URL", "http://127.0.0.1:9/")
    transport = FakeTransport(
        {"http://127.0.0.1:9/api/login": HttpReply(401, {}, None)}
    )

    register_formation("30-10", UNITS, 570, "pw", transport=transport)

    assert transport.calls[0][0] == "http://127.0.0.1:9/api/login"


def test_level_none_is_sent_as_null():
    transport = FakeTransport(
        {
            LOGIN_URL: OK_LOGIN,
            POST_URL: HttpReply(200, {"results": {"30-10": "added"}}, None),
        }
    )

    _register(transport, level=None)

    assert transport.calls[1][1]["level"] is None


def test_load_server_password_missing_file(tmp_path):
    assert load_server_password(tmp_path) == ""


def test_load_server_password_value(tmp_path):
    (tmp_path / "ClashOfCritters.toml").write_text(
        '[formation_server]\npassword = "pw"\n', encoding="utf-8"
    )

    assert load_server_password(tmp_path) == "pw"


class _Handler(http.server.BaseHTTPRequestHandler):
    seen: ClassVar[list[tuple[str, dict, str | None]]] = []

    def log_message(self, *args):
        pass

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        self.seen.append((self.path, body, self.headers.get("Cookie")))
        if self.path == "/api/login":
            code, payload = 200, {"ok": True}
        elif self.path == "/api/stages/30-10/formations":
            code, payload = 200, {"results": {"30-10": "added"}}
        else:
            code, payload = 422, {"error": "nope"}
        data = json.dumps(payload).encode()
        self.send_response(code)
        self.send_header("Content-Length", str(len(data)))
        if self.path == "/api/login":
            self.send_header("Set-Cookie", "tata_session=T0K; HttpOnly; Path=/")
        self.end_headers()
        self.wfile.write(data)


def test_urllib_transport_against_a_local_server():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    _Handler.seen = []
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    try:
        answer = register_formation("30-10", UNITS, 570, "pw", base_url=base)
        error = urllib_transport(f"{base}/other", {}, None)
    finally:
        server.shutdown()
        server.server_close()

    assert answer.status == "added"
    assert _Handler.seen[0] == ("/api/login", {"password": "pw"}, None)
    assert _Handler.seen[1][2] == "tata_session=T0K"
    assert (error.status, error.body) == (422, {"error": "nope"})


def test_urllib_transport_unreachable_raises_oserror():
    with pytest.raises(OSError):
        urllib_transport("http://127.0.0.1:1/api/login", {}, None)
