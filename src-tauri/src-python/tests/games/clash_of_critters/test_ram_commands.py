# ruff: noqa: E402
"""The body of the command that registers a formation read from RAM."""

import sys
from unittest.mock import MagicMock

# Same stand-ins as tests/test_tauri_queue_handler.py.
mock_pytauri = MagicMock()
mock_pytauri.Commands = MagicMock
mock_pytauri.AppHandle = MagicMock
mock_pytauri.Event = MagicMock
mock_pytauri.Listener = MagicMock
mock_pytauri.Manager = MagicMock
mock_pytauri.builder_factory = MagicMock
mock_pytauri.context_factory = MagicMock


class _MockEmitter:
    def emit(self, *args, **kwargs):
        pass


mock_pytauri.Emitter = _MockEmitter

sys.modules.setdefault("pytauri", mock_pytauri)
sys.modules.setdefault("adb_auto_player.ext_mod", MagicMock())

from adb_auto_player.__main__ import ProfileContext, RegisterFormationBody


def test_register_body_has_no_password_field():
    assert "password" not in RegisterFormationBody.model_fields


def test_register_body_fields():
    body = RegisterFormationBody(
        profile_index=0,
        stage="30-10",
        units=[{"row": 1, "col": 2, "evolution_id": "grass-4-3"}],
    )

    assert issubclass(RegisterFormationBody, ProfileContext)
    assert body.stage == "30-10"
    assert body.units[0].evolution_id == "grass-4-3"
    assert body.level is None
