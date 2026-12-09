"""Tests for the background watcher of the Zobo room."""

import threading

from adb_auto_player.games.clash_of_critters.zobo_room import (
    watcher as watcher_module,
)
from adb_auto_player.games.clash_of_critters.zobo_room.state import RoomState
from adb_auto_player.games.clash_of_critters.zobo_room.watcher import RoomWatcher

_WAIT = 5.0


def _state(n: int) -> RoomState:
    return RoomState(arena=8, room_id="30:627:8:5:2740", unit_tids=(2008,), read_at=n)


class ScriptedReader:
    """Returns scripted items (state or exception), then blocks on `release`."""

    def __init__(self, script: list) -> None:
        self._script = list(script)
        self.calls = 0
        self.consumed = [threading.Event() for _ in script]
        self.entered = [threading.Event() for _ in script]
        self.proceed = [threading.Event() for _ in script]
        for event in self.proceed:
            event.set()
        self.in_flight = threading.Event()
        self.release = threading.Event()

    def read(self) -> RoomState:
        index = self.calls
        self.calls += 1
        if index >= len(self._script):
            self.in_flight.set()
            self.release.wait(_WAIT)
            raise RuntimeError("released")
        self.entered[index].set()
        self.proceed[index].wait(_WAIT)
        item = self._script[index]
        self.consumed[index].set()
        if isinstance(item, Exception):
            raise item
        return item


def _wait_until_blocked(reader: ScriptedReader) -> None:
    assert reader.in_flight.wait(_WAIT)


def test_latest_is_none_until_first_read_and_has_reported_flips():
    reader = ScriptedReader([_state(1)])
    reader.proceed[0].clear()
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    assert watcher.latest() is None
    assert watcher.has_reported is False
    watcher.start()
    try:
        assert watcher.latest() is None
        assert watcher.has_reported is False
        reader.proceed[0].set()
        _wait_until_blocked(reader)
        assert watcher.latest() == _state(1)
        assert watcher.has_reported is True
        assert watcher.last_error is None
    finally:
        reader.release.set()
        watcher.stop()


def test_error_is_kept_then_cleared_by_the_next_good_read():
    boom = RuntimeError("bad read")
    reader = ScriptedReader([_state(1), boom, _state(2)])
    reader.proceed[2].clear()
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    watcher.start()
    try:
        # the third read is entered only after the error was stored, and held back
        assert reader.entered[2].wait(_WAIT)
        assert reader.consumed[2].is_set() is False
        assert watcher.last_error is boom
        assert watcher.latest() == _state(1)  # last good state is kept
        reader.proceed[2].set()
        _wait_until_blocked(reader)
        assert watcher.latest() == _state(2)
        assert watcher.last_error is None
    finally:
        reader.release.set()
        watcher.stop()


def test_error_first_counts_as_reported_without_a_state():
    boom = ValueError("setup")
    reader = ScriptedReader([boom])
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    watcher.start()
    try:
        _wait_until_blocked(reader)
        assert watcher.has_reported is True
        assert watcher.latest() is None
        assert watcher.last_error is boom
    finally:
        reader.release.set()
        watcher.stop()


def test_reader_recovers_after_exceptions_and_keeps_polling():
    reader = ScriptedReader(
        [RuntimeError("a"), OSError("b"), _state(1), RuntimeError("c"), _state(2)]
    )
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    watcher.start()
    try:
        _wait_until_blocked(reader)
        assert reader.calls == 6  # five scripted reads, then blocked in the sixth
        assert watcher.latest() == _state(2)
        assert watcher.last_error is None
    finally:
        reader.release.set()
        watcher.stop()


def test_stop_while_a_read_is_in_flight_joins():
    reader = ScriptedReader([])
    watcher = RoomWatcher(reader, retry_seconds=60.0)
    watcher.start()
    _wait_until_blocked(reader)
    stopper = threading.Thread(target=watcher.stop)
    stopper.start()
    reader.release.set()
    stopper.join(_WAIT)
    assert not stopper.is_alive()
    assert reader.calls == 1  # the long retry wait was cut short by stop()


def test_stop_is_idempotent_and_start_twice_is_a_no_op():
    reader = ScriptedReader([_state(1)])
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    watcher.start()
    watcher.start()
    try:
        _wait_until_blocked(reader)
        assert reader.calls == 2  # one thread only: one read in flight
        threads = [t for t in threading.enumerate() if t.daemon and t.is_alive()]
        assert sum(1 for t in threads if t.name == "zobo-room-watcher") == 1
    finally:
        reader.release.set()
        watcher.stop()
        watcher.stop()


def test_watcher_error_count_counts_consecutive_failures_and_resets():
    reader = ScriptedReader(
        [
            RuntimeError("a"),
            OSError("b"),
            RuntimeError("c"),
            _state(1),
            RuntimeError("d"),
        ]
    )
    reader.proceed[3].clear()
    reader.proceed[4].clear()
    watcher = RoomWatcher(reader, retry_seconds=0.0)
    assert watcher.error_count == 0
    watcher.start()
    try:
        assert reader.entered[3].wait(_WAIT)
        assert watcher.error_count == 3  # three failures in a row
        reader.proceed[3].set()
        assert reader.entered[4].wait(_WAIT)
        assert watcher.error_count == 0  # a good read resets it
        reader.proceed[4].set()
        _wait_until_blocked(reader)
        assert watcher.error_count == 1
    finally:
        reader.release.set()
        watcher.stop()


def test_default_retry_is_short():
    assert watcher_module.DEFAULT_RETRY_SECONDS == 0.3
