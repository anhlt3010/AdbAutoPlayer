"""Offline tests of the quick formation deploy (no device needed)."""

import base64
import logging
import queue
import re
import tempfile
import threading
import time
import unittest
import unittest.mock
from pathlib import Path

import pytest
from adb_auto_player.games.clash_of_critters.quick_formation import (
    DeployResult,
    QuickDeployer,
    QuickDeployError,
    RootUnavailable,
    TatariMap,
    UnknownTatari,
    UnsupportedLayout,
    cell_for,
)
from adb_auto_player.games.clash_of_critters.quick_formation import luabc as bc
from adb_auto_player.games.clash_of_critters.quick_formation.memory import DeviceMemory
from adb_auto_player.games.clash_of_critters.quick_formation.patcher import build_code
from adb_auto_player.games.clash_of_critters.quick_formation.rootshell import (
    PersistentRootShell,
    make_shell,
)


class FakeDevice:
    """A tiny fake of the device shell: one process with a flat memory image."""

    def __init__(self) -> None:
        self.memory = bytearray(range(256)) * 128  # 32 KB, 8 pages
        self.commands: list[str] = []

    def __call__(self, command: str) -> str:
        self.commands.append(command)
        if command.startswith("pidof"):
            return "4242\n"
        inner = re.match(r'su -c "(.*)"$', command, re.S).group(1)
        if inner.startswith("cat /proc/4242/maps"):
            return "10000-18000 r-xp 00000000 00:00 0 /data/app/lib/libigame.so\n"
        if "base64 -d" in inner:
            b64, seek = re.search(r"echo (\S+) \|.*seek=(\d+)", inner).groups()
            data = base64.b64decode(b64)
            self.memory[
                int(seek) * 4 - 0x10000 : int(seek) * 4 - 0x10000 + len(data)
            ] = data
            return ""
        out = []
        for part in re.split(r"; (?=echo @)", inner):
            marker = re.match(r"echo @(\w+)", part).group(1)
            skip, count = (
                int(x) for x in re.search(r"skip=(\d+) count=(\d+)", part).groups()
            )
            start = skip * 4096 - 0x10000
            chunk = bytes(self.memory[start : start + count * 4096])
            out.append(f"@{marker}")
            out += [
                " " + " ".join(f"{b:02x}" for b in chunk[i : i + 16])
                for i in range(0, len(chunk), 16)
            ]
        return "\n".join(out)


class CellTests(unittest.TestCase):
    def test_battle_grid(self):
        self.assertEqual(cell_for(1, 5), (5, 5))  # top row, right column
        self.assertEqual(cell_for(5, 1), (1, 1))  # bottom row, left column
        self.assertEqual(cell_for(3, 3), (3, 3))

    def test_dojo_grid(self):
        # Measured live on the Võ Đường screen: x = col + 1, y = 5 - row.
        self.assertEqual(cell_for(1, 1, "dojo"), (2, 4))  # top row, left column
        self.assertEqual(cell_for(4, 3, "dojo"), (4, 1))  # bottom row, right column
        self.assertEqual(cell_for(2, 2, "dojo"), (3, 3))
        with self.assertRaises(ValueError):
            cell_for(5, 1, "dojo")
        with self.assertRaises(ValueError):
            cell_for(1, 4, "dojo")

    def test_other_layouts_are_refused(self):
        with self.assertRaises(UnsupportedLayout):
            cell_for(1, 1, "pvp")
        with self.assertRaises(ValueError):
            cell_for(6, 1)


class MappingTests(unittest.TestCase):
    def test_rank_rule_and_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            mapping = TatariMap(override_file=Path(tmp, "o.json"))
            self.assertEqual(mapping.tid("rock-5"), 24)  # Punchimp / Monkey
            self.assertEqual(mapping.tid("fire-9"), 42)  # Tindercub / FireTiger
            mapping.set_override("fire-9", 99)
            self.assertEqual(
                TatariMap(override_file=Path(tmp, "o.json")).tid("fire-9"), 99
            )
            mapping.clear_override("fire-9")
            self.assertEqual(mapping.tid("fire-9"), 42)
            with self.assertRaises(UnknownTatari):
                mapping.tid("fire-99")

    def test_wiki_order_is_not_tid_order_for_rock_1_and_2(self):
        # Regression: quick deploy put Rockhog (wiki rock-1) where Snoozebo
        # (rock-2) belonged. Game species: tid 4 Hedgehog, tid 9 Boar.
        mapping = TatariMap(override_file=Path(tempfile.gettempdir(), "none.json"))
        self.assertEqual(mapping.tid("rock-1"), 9)  # Mudrump/Rockhog = Boar
        self.assertEqual(mapping.tid("rock-2"), 4)  # Dozy/Snoozebo = Hedgehog
        self.assertEqual(mapping.tid("rock-15"), 74)  # Sharpup... = Dachshund

    def test_every_element_has_its_species(self):
        counts = {}
        for key, tid in TatariMap().items().items():
            counts.setdefault(key.split("-")[0], set()).add(tid)
        self.assertEqual(
            {k: len(v) for k, v in counts.items()},
            {"water": 14, "fire": 14, "grass": 14, "rock": 15, "lightning": 14},
        )


class CodeTests(unittest.TestCase):
    def test_jumps_land_where_intended(self):
        cells = [(24, 3, 5), (12, 1, 1), (7, 5, 2)]
        code = build_code(cells)
        names = [bc.OPS[w & 127] for w in code]
        self.assertEqual(names.count("SETI"), 2 * len(cells))
        prep, loop = names.index("FORPREP"), names.index("FORLOOP")
        self.assertEqual(names[-1], "RETURN0")
        self.assertEqual(
            prep + 1 + (code[prep] >> 15) + 1, len(code) - 1
        )  # empty list skips to RETURN0
        self.assertEqual(
            loop + 1 - (code[loop] >> 15), prep + 1
        )  # loop returns to the body
        jmp = names.index("JMP")
        self.assertEqual(
            jmp + 1 + (code[jmp] >> 7) - ((1 << 24) - 1), loop
        )  # "no cell" goes to FORLOOP

    def test_fits_in_the_original_function(self):
        self.assertLessEqual(len(build_code([(i + 1, 1, 1) for i in range(15)])), 177)

    def test_tid_must_fit_an_immediate(self):
        with self.assertRaises(ValueError):
            build_code([(300, 1, 1)])


class MemoryTests(unittest.TestCase):
    def test_read_write_roundtrip_and_batching(self):
        device = FakeDevice()
        mem = DeviceMemory(device)
        mem.attach()
        self.assertEqual(mem.module_base("libigame.so"), 0x10000)
        self.assertEqual(mem.read(0x10000 + 5, 4), bytes([5, 6, 7, 8]))
        mem.prefetch([(0x10000 + 4096 * 3, 8), (0x10000 + 4096 * 6, 8)])
        before = len(device.commands)
        self.assertEqual(mem.read(0x10000 + 4096 * 6 + 1, 2), bytes([1, 2]))
        self.assertEqual(len(device.commands), before)  # served from the cache
        mem.write(0x10000 + 64, bytes([9, 9, 9, 9, 8, 8, 8, 8]))
        self.assertEqual(mem.read(0x10000 + 64, 8), bytes([9, 9, 9, 9, 8, 8, 8, 8]))

    def test_error_shows_what_su_answered(self):
        def shell(command: str) -> str:
            if command.startswith("pidof"):
                return "4242\n"
            return "/system/bin/sh: su: inaccessible or not found\n"

        with self.assertRaises(RootUnavailable) as ctx:
            DeviceMemory(shell).attach()
        self.assertIn("su: inaccessible or not found", str(ctx.exception))
        self.assertIn("'su 0 sh -c'", str(ctx.exception))

    def test_falls_back_to_another_su_syntax(self):
        commands: list[str] = []

        def shell(command: str) -> str:
            commands.append(command)
            if command.startswith("pidof"):
                return "4242\n"
            if command.startswith("su 0 sh -c"):
                return "10000-18000 r-xp 00000000 00:00 0 /lib/libigame.so\n"
            return "su: invalid uid/gid '-c'\n"

        mem = DeviceMemory(shell)
        mem.attach()
        self.assertEqual(mem.module_base("libigame.so"), 0x10000)
        mem.run_root("id")
        self.assertTrue(commands[-1].startswith("su 0 sh -c"))  # kept for later calls

    def test_unaligned_write_is_refused(self):
        mem = DeviceMemory(FakeDevice())
        mem.attach()
        with self.assertRaises(ValueError):
            mem.write(0x10001, b"1234")


class DeployerTests(unittest.TestCase):
    def test_cells_from_units(self):
        deployer = QuickDeployer(FakeDevice(), lambda: None)
        units = [
            {"row": 1, "col": 5, "tatari_id": "water-12"},
            {"row": 5, "col": 1, "tatari_id": "rock-4"},
        ]
        self.assertEqual(deployer.cells(units), [(56, 5, 5), (19, 1, 1)])

    def test_unverified_result_is_never_complete(self):
        self.assertFalse(DeployResult(0, 15, verified=False).complete)
        self.assertTrue(DeployResult(15, 15).complete)
        self.assertFalse(DeployResult(14, 15).complete)


class NoRootTests(unittest.TestCase):
    """Every way the device can refuse must end in QuickDeployError (drag fallback)."""

    _MAPS = "10000000-10001000 r--p 00000000 00:00 0 /x/libigame.so\n"
    _UNITS = ({"row": 1, "col": 1, "tatari_id": "rock-5"},)

    def _deploy(self, shell):
        QuickDeployer(shell, lambda: None).deploy(self._UNITS)

    def test_no_su_raises_root_unavailable(self):
        def shell(cmd):
            if cmd.startswith("pidof"):
                return b"1234"
            return b"/system/bin/sh: su: inaccessible or not found\n"

        with self.assertRaises(RootUnavailable):
            self._deploy(shell)

    def test_unreadable_game_memory_is_a_quick_deploy_error(self):
        def shell(cmd):
            if cmd.startswith("pidof"):
                return b"1234"
            return self._MAPS.encode() if "/maps" in cmd else b""

        with self.assertRaises(QuickDeployError):
            self._deploy(shell)

    def test_failed_install_restores_the_original(self):
        deployer = QuickDeployer(lambda cmd: b"", lambda: None)
        deployer._memory = unittest.mock.MagicMock()
        deployer._memory.attach.return_value = 1
        deployer._patcher = unittest.mock.MagicMock()
        deployer._patcher.install.side_effect = RuntimeError("write did not stick")
        with self.assertRaises(QuickDeployError):
            deployer.deploy(self._UNITS)
        deployer._patcher.restore.assert_called_once_with()


# -- known runs and prefetch_known ------------------------------------------------
PAGE = 4096
BASE = 0x10000
KNOWN_CAP = 4096
CAP_EXTRA = 10


def _attached() -> tuple[FakeDevice, DeviceMemory]:
    device = FakeDevice()
    mem = DeviceMemory(device)
    mem.attach()
    return device, mem


def test_memory_records_runs_and_exposes_them_after_clear_cache():
    _, mem = _attached()
    assert mem.known_runs == ()
    mem.read(BASE + 5, 4)
    mem.read(BASE + 5, 4)  # de-duplicated
    mem.prefetch([(BASE + PAGE * 3, 8), (BASE + 5, 4)])
    assert mem.known_runs == ()  # only after clear_cache
    mem.clear_cache()
    assert mem.known_runs == ((BASE + 5, 4), (BASE + PAGE * 3, 8))
    mem.clear_cache()
    assert mem.known_runs == ()  # nothing was read in between
    for i in range(KNOWN_CAP + CAP_EXTRA):
        mem.prefetch([(BASE + (i % 8) * PAGE + i % PAGE, 1)])
    mem.clear_cache()
    assert len(mem.known_runs) == KNOWN_CAP


def test_prefetch_known_fetches_all_runs_in_one_adb_call():
    device, mem = _attached()
    runs = [(BASE + PAGE * i + 7, 8) for i in (0, 2, 5)]
    before = len(device.commands)
    mem.prefetch_known(runs)
    assert len(device.commands) == before + 1
    for addr, size in runs:
        mem.read(addr, size)
    assert len(device.commands) == before + 1  # served from the cache
    mem.clear_cache()
    assert mem.known_runs == tuple(runs)  # fetched runs count as touched


# -- PersistentRootShell ---------------------------------------------------------
class _Stdin:
    def __init__(self, proc):
        self.proc = proc

    def write(self, data: bytes) -> None:
        self.proc.on_write(data.decode())

    def flush(self) -> None:
        pass

    def close(self) -> None:
        pass


class _Stdout:
    def __init__(self, proc):
        self.proc = proc

    def read1(self, _size: int) -> bytes:
        return self.proc.out.get()

    def close(self) -> None:
        pass


class FakeProc:
    """A fake ``adb shell`` process: runs the handler per command, marks the end."""

    def __init__(self, handler, *, broken=False, silent=False):
        self.handler = handler
        self.broken = broken
        self.silent = silent
        self.out = queue.Queue()
        self.commands = []
        self.su_lines = 0
        self.killed = False
        self.stdin = _Stdin(self)
        self.stdout = _Stdout(self)

    def on_write(self, text: str) -> None:
        if self.broken:
            raise BrokenPipeError("pipe")
        if text == "su\n":
            self.su_lines += 1
            return
        command, marker_line, _ = text.split("\n")
        marker = re.search(r"echo (@@END\S+?:)\$__rc", marker_line).group(1)
        self.commands.append(command)
        if self.silent:
            return
        reply = self.handler(command) + b"\n" + marker.encode() + b"0\n"
        middle = len(reply) - 3  # split inside the marker line
        self.out.put(reply[:middle])
        self.out.put(reply[middle:])

    def poll(self):
        return 0 if self.killed else None

    def kill(self) -> None:
        self.killed = True
        self.out.put(b"")

    def wait(self, _timeout=None) -> int:
        return 0


class Spawner:
    def __init__(self, handler, **flags):
        self.handler = handler
        self.flags = flags
        self.procs = []
        self.argvs = []

    def __call__(self, argv):
        self.argvs.append(argv)
        index = len(self.procs)
        broken = self.flags.get("broken_first", 0) > index
        proc = FakeProc(
            self.handler,
            broken=broken or self.flags.get("always_broken", False),
            silent=self.flags.get("silent", False),
        )
        self.procs.append(proc)
        return proc


def _echo_handler(command: str) -> bytes:
    return f"out:{command}".encode()


def test_persistent_shell_runs_many_commands_in_one_process():
    spawner = Spawner(_echo_handler)
    shell = PersistentRootShell("adb", "emu:1", spawn=spawner)
    outs = [shell("one"), shell("two"), shell("three")]
    assert outs == [b"out:one", b"out:two", b"out:three"]
    assert len(spawner.procs) == 1
    assert spawner.argvs[0] == ["adb", "-s", "emu:1", "shell"]
    assert spawner.procs[0].su_lines == 1
    assert spawner.procs[0].commands == ["one", "two", "three"]


def test_persistent_shell_strips_the_su_wrapper_and_does_not_double_wrap():
    spawner = Spawner(_echo_handler)
    shell = PersistentRootShell("adb", "s", spawn=spawner)
    assert shell('su -c "cat /proc/1/maps"') == b"out:cat /proc/1/maps"
    assert shell('su 0 sh -c "id"') == b"out:id"
    assert shell("pidof com.x") == b"out:pidof com.x"
    assert spawner.procs[0].commands == ["cat /proc/1/maps", "id", "pidof com.x"]


def test_persistent_shell_returns_binary_safe_output_and_survives_blank_lines():
    payload = {
        "bin": bytes(range(256)),
        "blank": b"\n\nx\n\n",
        "nonl": b"no newline",
        "empty": b"",
    }
    spawner = Spawner(lambda command: payload[command])
    shell = PersistentRootShell("adb", "s", spawn=spawner)
    for name, data in payload.items():
        assert shell(name) == data


def test_persistent_shell_restarts_once_after_a_broken_pipe():
    spawner = Spawner(_echo_handler, broken_first=1)
    shell = PersistentRootShell("adb", "s", spawn=spawner)
    assert shell("x") == b"out:x"
    assert len(spawner.procs) == 2
    assert spawner.procs[0].killed

    failing = Spawner(_echo_handler, always_broken=True)
    shell = PersistentRootShell("adb", "s", spawn=failing)
    with pytest.raises(RuntimeError):
        shell("x")
    assert len(failing.procs) == 2


def test_persistent_shell_times_out_and_kills_the_process():
    spawner = Spawner(_echo_handler, silent=True)
    shell = PersistentRootShell("adb", "s", spawn=spawner, timeout=0.05)
    with pytest.raises(RuntimeError, match="no answer"):
        shell("x")
    assert all(proc.killed for proc in spawner.procs)


def test_persistent_shell_close_is_idempotent():
    spawner = Spawner(_echo_handler)
    PersistentRootShell("adb", "s", spawn=spawner).close()  # never started
    assert spawner.procs == []
    shell = PersistentRootShell("adb", "s", spawn=spawner)
    shell("x")
    shell.close()
    shell.close()
    assert spawner.procs[0].killed
    with PersistentRootShell("adb", "s", spawn=spawner) as other:
        other("y")
    assert spawner.procs[1].killed


def test_make_shell_falls_back_to_the_per_call_shell_when_the_session_fails(caplog):
    caplog.set_level(logging.WARNING)
    spawner = Spawner(_echo_handler, always_broken=True)

    def per_call(command: str) -> bytes:
        return b"plain"

    shell = make_shell("adb", "s", fallback=per_call, spawn=spawner)
    assert shell is per_call
    assert shell("x") == b"plain"
    warnings = [r for r in caplog.records if r.levelno == logging.WARNING]
    assert len(warnings) == 1


def test_make_shell_returns_the_session_when_it_is_root():
    answers = {"echo ok": b"ok", "id -u": b"0\n"}
    shell = make_shell("adb", "s", spawn=Spawner(lambda c: answers[c]))
    assert isinstance(shell, PersistentRootShell)
    shell.close()


def test_make_shell_falls_back_when_the_session_is_not_root():
    answers = {"echo ok": b"ok", "id -u": b"2000\n"}

    def per_call(command: str) -> bytes:
        return b"plain"

    shell = make_shell(
        "adb", "s", fallback=per_call, spawn=Spawner(lambda c: answers[c])
    )
    assert shell is per_call


def test_close_does_not_wait_for_a_running_command():
    spawner = Spawner(_echo_handler, silent=True)
    shell = PersistentRootShell("adb", "s", spawn=spawner, timeout=5)
    errors: list[Exception] = []
    worker = threading.Thread(target=lambda: _swallow(shell, "x", errors), daemon=True)
    worker.start()
    deadline = time.monotonic() + 2
    while not spawner.procs or not spawner.procs[0].commands:
        assert time.monotonic() < deadline, "the command never started"
        time.sleep(0.01)

    started = time.monotonic()
    shell.close()
    assert time.monotonic() - started < 1
    worker.join(2)

    assert not worker.is_alive()
    assert spawner.procs[0].killed
    assert len(spawner.procs) == 1  # no process was started after the close
    assert len(errors) == 1
    assert isinstance(errors[0], RuntimeError)
    with pytest.raises(RuntimeError, match="closed"):
        shell("y")
    assert len(spawner.procs) == 1


def test_close_while_a_process_is_starting_kills_it():
    shell_holder = []
    procs = []

    def spawn(argv):
        proc = FakeProc(_echo_handler)
        procs.append(proc)
        shell_holder[0].close()  # close() lands between spawn and registration
        return proc

    shell = PersistentRootShell("adb", "s", spawn=spawn)
    shell_holder.append(shell)
    with pytest.raises(RuntimeError, match="closed"):
        shell("x")
    assert len(procs) == 1
    assert procs[0].killed


def _swallow(shell, command: str, errors: list) -> None:
    try:
        shell(command)
    except RuntimeError as error:
        errors.append(error)


def test_retry_also_handles_value_error():
    class _ClosedStdin(_Stdin):
        def write(self, data: bytes) -> None:
            raise ValueError("I/O operation on closed file")

    made = []

    def spawn(argv):
        proc = FakeProc(_echo_handler)
        if not made:
            proc.stdin = _ClosedStdin(proc)
        made.append(proc)
        return proc

    shell = PersistentRootShell("adb", "s", spawn=spawn)
    assert shell("x") == b"out:x"
    assert len(made) == 2
    assert made[0].killed


if __name__ == "__main__":
    unittest.main()
