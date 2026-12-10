"""Background reader of the Zobo room (standard library only)."""

import threading
from typing import Protocol

from .state import RoomState

STOP_JOIN_SECONDS = 10.0
DEFAULT_RETRY_SECONDS = 0.3


class Reader(Protocol):
    """Anything that can read the room state."""

    def read(self) -> RoomState:
        """Return the current room state, or raise when it cannot be read."""
        ...


class RoomWatcher:
    """Reads the room back to back in a daemon thread and keeps the latest result.

    A good read is stored and the next one starts at once. Any exception is kept
    in ``last_error`` (cleared by the next good read) and the read is retried
    after ``retry_seconds``. The last good state is kept while reads fail; the
    caller judges staleness from ``RoomState.read_at``.
    """

    def __init__(self, reader: Reader, *, retry_seconds: float = DEFAULT_RETRY_SECONDS):
        self._reader = reader
        self._retry_seconds = retry_seconds
        self._lock = threading.Lock()
        self._stop_event = threading.Event()
        self._thread: threading.Thread | None = None
        self._state: RoomState | None = None
        self._error: Exception | None = None
        self._reported = False
        self._error_count = 0

    def start(self) -> None:
        """Start the thread (a second call is a no-op)."""
        with self._lock:
            if self._thread is not None:
                return
            self._thread = threading.Thread(
                target=self._run, name="zobo-room-watcher", daemon=True
            )
            thread = self._thread
        thread.start()

    def stop(self) -> None:
        """Ask the thread to stop and wait for it (idempotent)."""
        self._stop_event.set()
        with self._lock:
            thread = self._thread
        if thread is not None and thread is not threading.current_thread():
            thread.join(STOP_JOIN_SECONDS)

    def latest(self) -> RoomState | None:
        """Return the last good state, or None before the first good read."""
        with self._lock:
            return self._state

    @property
    def last_error(self) -> Exception | None:
        """The error of the last read, None after a good read."""
        with self._lock:
            return self._error

    @property
    def error_count(self) -> int:
        """Failed reads in a row (0 after a good read)."""
        with self._lock:
            return self._error_count

    @property
    def has_reported(self) -> bool:
        """True once a state or an error was stored (never goes back)."""
        with self._lock:
            return self._reported

    def _run(self) -> None:
        while not self._stop_event.is_set():
            try:
                state = self._reader.read()
            except Exception as error:
                with self._lock:
                    self._error = error
                    self._error_count += 1
                    self._reported = True
                self._stop_event.wait(self._retry_seconds)
                continue
            with self._lock:
                self._state = state
                self._error = None
                self._error_count = 0
                self._reported = True
