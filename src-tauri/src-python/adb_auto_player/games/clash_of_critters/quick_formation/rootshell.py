"""One long-lived root shell on the device, so a RAM scan pays no process spawn.

``adb shell <command>`` costs a new process and a new ``su`` per call (about
0.17 s); a scan makes about a dozen calls. ``PersistentRootShell`` keeps one
``adb shell`` process open, starts ``su`` once and runs every command inside it.
Standard library only. Read only: it sends the commands it is given and nothing else.
"""

from __future__ import annotations

import logging
import queue
import re
import subprocess
import threading
import time
import uuid
from collections.abc import Callable
from typing import Any

COMMAND_TIMEOUT_SECONDS = 60
_READ_CHUNK = 65536
_MAX_ATTEMPTS = 2  # the command and one retry on a fresh process
_KILL_WAIT_SECONDS = 2.0
_CLOSED_MESSAGE = "the shell is closed"
_STARTUP_COMMAND = "echo ok"
_ROOT_CHECK_COMMAND = "id -u"
_ROOT_UID = b"0"
# ``DeviceMemory`` wraps a command as ``su -c "..."`` (or another su syntax); inside a
# root session the wrapper is dropped and the inner text runs as it is.
_SU_WRAPPER = re.compile(r'^\s*su(?: 0 sh -c| root -c| -c)? "(.*)"\s*$', re.S)

# Runs one shell command on the device and returns its stdout.
Shell = Callable[[str], "bytes | str"]
Spawn = Callable[[list[str]], Any]


def _spawn_process(argv: list[str]) -> subprocess.Popen:
    kwargs: dict[str, Any] = {}
    if hasattr(subprocess, "CREATE_NO_WINDOW"):
        kwargs["creationflags"] = subprocess.CREATE_NO_WINDOW
    return subprocess.Popen(
        argv,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        **kwargs,
    )


class _Session:
    """A running ``adb shell`` process with a thread that queues its output."""

    def __init__(self, process: Any) -> None:
        self.process = process
        self.chunks: queue.Queue[bytes | None] = queue.Queue()
        self.buffer = bytearray()
        threading.Thread(
            target=self._pump, name="root-shell-reader", daemon=True
        ).start()

    def _pump(self) -> None:
        try:
            while True:
                chunk = self.process.stdout.read1(_READ_CHUNK)
                if not chunk:
                    break
                self.chunks.put(bytes(chunk))
        except (OSError, ValueError):
            pass
        self.chunks.put(None)

    def alive(self) -> bool:
        return self.process.poll() is None

    def kill(self) -> None:
        try:
            self.process.kill()
        except OSError:
            pass
        try:
            self.process.wait(_KILL_WAIT_SECONDS)
        except Exception:
            pass
        for stream in (self.process.stdin, self.process.stdout):
            try:
                stream.close()
            except Exception:
                pass


class PersistentRootShell:
    """A ``Shell`` that runs every command in one open root ``adb shell``."""

    def __init__(
        self,
        adb_path: str,
        serial: str,
        *,
        su: str = "su",
        timeout: float = COMMAND_TIMEOUT_SECONDS,
        host: str | None = None,
        port: int | None = None,
        spawn: Spawn = _spawn_process,
    ) -> None:
        """Prepare the shell (the process starts with the first command).

        Args:
            adb_path: Path of the adb executable.
            serial: Device serial given to ``adb -s``.
            su: Command that turns the session into a root shell ("" = already).
            timeout: Seconds one command may take.
            host: Address of the adb server, adb's default when None.
            port: Port of the adb server, adb's default when None.
            spawn: Starts the process from an argument list (tests replace it).
        """
        self._argv = [adb_path]
        if host is not None:
            self._argv += ["-H", host]
        if port is not None:
            self._argv += ["-P", str(port)]
        self._argv += ["-s", serial, "shell"]
        self._su = su
        self._timeout = timeout
        self._spawn = spawn
        self._lock = threading.Lock()
        # Guards ``_session`` and ``_closed`` (``close`` never waits for ``_lock``).
        self._state_lock = threading.Lock()
        self._closed = False
        self._session: _Session | None = None
        self._token = uuid.uuid4().hex[:12]
        self._counter = 0

    def __call__(self, command: str) -> bytes:
        """Run ``command`` as root and return its output.

        A ``su -c "..."`` wrapper is removed first. On a broken pipe, EOF, timeout
        or dead process the process is replaced and the command runs once more.
        After ``close`` it raises at once and never starts a process.

        Raises:
            RuntimeError: When the command failed on a fresh process too, or the
                shell was closed.
        """
        wrapped = _SU_WRAPPER.match(command)
        text = wrapped.group(1) if wrapped else command
        with self._lock:
            last: Exception | None = None
            for _ in range(_MAX_ATTEMPTS):
                if self._closed:
                    raise RuntimeError(_CLOSED_MESSAGE)
                try:
                    return self._run(text)
                except (
                    OSError,
                    EOFError,
                    TimeoutError,
                    RuntimeError,
                    ValueError,
                ) as error:
                    last = error
                    self._drop()
                    if self._closed:
                        raise RuntimeError(_CLOSED_MESSAGE) from error
            raise RuntimeError(f"root shell failed: {last}") from last

    def close(self) -> None:
        """Kill the process (idempotent), without waiting for a running command.

        The process dies, so a command in flight on another thread fails at once
        instead of holding the lock until its timeout, and it is not retried: a
        closed shell never starts another process.
        """
        with self._state_lock:
            self._closed = True
        self._drop()

    def __enter__(self) -> PersistentRootShell:
        """Return the shell (it is closed on exit)."""
        return self

    def __exit__(self, *_exc: object) -> None:
        """Close the shell."""
        self.close()

    # -- internals ---------------------------------------------------------------
    def _drop(self) -> None:
        with self._state_lock:
            session, self._session = self._session, None
        if session is not None:
            session.kill()

    def _ensure(self) -> _Session:
        if self._session is not None and self._session.alive():
            return self._session
        self._drop()
        if self._closed:
            raise RuntimeError(_CLOSED_MESSAGE)
        session = _Session(self._spawn(self._argv))
        with self._state_lock:
            closed = self._closed
            if not closed:
                self._session = session
        if closed:  # close() came while the process was starting
            session.kill()
            raise RuntimeError(_CLOSED_MESSAGE)
        if self._su:
            self._write(session, f"{self._su}\n")
        return session

    @staticmethod
    def _write(session: _Session, text: str) -> None:
        session.process.stdin.write(text.encode())
        session.process.stdin.flush()

    def _run(self, command: str) -> bytes:
        session = self._ensure()
        self._counter += 1
        marker = f"@@END{self._token}x{self._counter}:".encode()
        # ``echo`` adds one newline so the marker starts a line even after output
        # without a trailing newline; that one newline is cut from the result.
        self._write(
            session,
            f"{command}\n__rc=$?; echo; echo {marker.decode()}$__rc\n",
        )
        deadline = time.monotonic() + self._timeout
        buffer = session.buffer
        while True:
            found = buffer.find(marker)
            if found >= 0 and buffer.find(b"\n", found) >= 0:
                break
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"no answer within {self._timeout:g} s")
            try:
                chunk = session.chunks.get(timeout=remaining)
            except queue.Empty:
                raise TimeoutError(f"no answer within {self._timeout:g} s") from None
            if chunk is None:
                raise EOFError("the shell closed")
            buffer += chunk
        out = bytes(buffer[:found])
        del buffer[: buffer.find(b"\n", found) + 1]
        return out[:-1] if out.endswith(b"\n") else out


def _plain_shell(
    adb_path: str, serial: str, host: str | None, port: int | None
) -> Shell:
    argv = [adb_path]
    if host is not None:
        argv += ["-H", host]
    if port is not None:
        argv += ["-P", str(port)]
    argv += ["-s", serial, "shell"]

    def shell(command: str) -> bytes:
        return subprocess.check_output(
            [*argv, command], timeout=COMMAND_TIMEOUT_SECONDS
        )

    return shell


def make_shell(
    adb_path: str,
    serial: str,
    *,
    fallback: Shell | None = None,
    host: str | None = None,
    port: int | None = None,
    spawn: Spawn = _spawn_process,
    timeout: float = COMMAND_TIMEOUT_SECONDS,
) -> Shell:
    """Return a persistent root shell, or the per-call shell when it cannot work.

    Args:
        adb_path: Path of the adb executable.
        serial: Device serial.
        fallback: The per-call shell to use when the session fails (a plain
            ``adb -s <serial> shell`` function when None).
        host: Address of the adb server, adb's default when None.
        port: Port of the adb server, adb's default when None.
        spawn: Starts the process (tests replace it).
        timeout: Seconds one command may take.

    Returns:
        A callable running one shell command and returning its output. A
        persistent shell has a ``close`` method; the fallback has none.
    """
    session = PersistentRootShell(
        adb_path, serial, host=host, port=port, spawn=spawn, timeout=timeout
    )
    try:
        answer = session(_STARTUP_COMMAND)
        uid = session(_ROOT_CHECK_COMMAND).strip()
        if answer.strip() != b"ok":
            raise RuntimeError(f"unexpected answer {answer[:40]!r}")
        if uid != _ROOT_UID:
            raise RuntimeError(f"not root (uid {uid[:20]!r})")
        return session
    except Exception as error:
        session.close()
        logging.warning(
            f"Persistent root shell unavailable ({error}); using one adb call per "
            "command."
        )
        return fallback or _plain_shell(adb_path, serial, host, port)
