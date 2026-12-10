# Zobo Hunt boss-only rooms Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `zobo_hunt` enters Vienzobo (or the highest enterable arena), shoots and presses the buffs only while the arena's top boss is in the room (read from the game's RAM), and leaves the room at once when there is no top boss, the boss is gone, or the room cannot be read.

**Architecture:** A new package `games/clash_of_critters/zobo_room/` holds everything that touches RAM or decides: pure `RoomState`/`decide`, a batched `TrapRoomReader`, a background `RoomWatcher` thread and a read-only `status` command. A new `ZoboHuntMixin` (`zobo_hunt.py`, like `RallyMixin`) holds the screen side (arena choice, entering, fighting, leaving, the room loop); `main.py` keeps only the registered command. The old blind hold-and-buff loop is deleted.

**Tech Stack:** Python 3.12, `quick_formation` (`DeviceMemory`, `LuaState`), threading, OpenCV template matching, pytest, Pydantic settings.

**Spec:** `docs/superpowers/specs/2026-12-05-coc-zobo-hunt-boss-design.md` (read it first; the measured RAM facts are also in the memory note `zobo-hunt-ram-findings`).

## Global Constraints

- Python 3.12 target, ruff line length 88, `X | None` typing, no `time.time` (use `time.monotonic()`), no bare literals in comparisons (module constants), `Point` equality is always true (compare `(p.x, p.y)`).
- Read only: the reader never writes to the game's memory.
- Top boss of a room = `2000 + min(arena, 8)`; arena of a room = third `:` part of `_roomID` (`30:627:8:5:2740` is arena 8); a state is ready only when `_roomID` is set, the arena in it equals `_dungeonID`, `1 <= arena <= 10` and the unit list (zeros dropped) is not empty.
- Settings defaults: `room_ready_timeout_seconds` 8, `max_state_age_seconds` 8, `hold_seconds` 1. Stop after 3 unreadable rooms in a row. Leave = tap the X every 2 s, at most 5 times, until the start screen shows.
- The first room of a run keeps the `_START_SCREEN_WAIT_SECONDS` (20 s) wait for the player; later rooms press "Bắt Đầu Ngay" at once. The first press waits until the watcher has reported a state or an error.
- Package `zobo_room` modules `state`, `decision`, `watcher` use only the standard library, so `python -m zobo_room status` runs from `games/clash_of_critters/` with a bare Python (like `quick_formation`); `reader` imports `DeviceMemory` and `LuaState` with a `try: from adb_auto_player.games.clash_of_critters.quick_formation... except ImportError: from quick_formation...`.
- Tests: run only the new/changed files from `src-tauri/` (`uv run pytest src-python/tests/games/clash_of_critters/<file> -q`), never the full suite, and show each pass count. Ruff from the repo root: `uvx ruff check --fix` then `uvx ruff format`. No git commits unless the user asks for them in this session; the commit steps below are skipped otherwise.
- Templates are crops of real 1080x1920 captures; new settings fields appear in a profile only after its settings are reset; a patch zip carries Python and templates only.

## Review Focus

- `_roomID` set but every `_unitTid` is 0 or `_units` empty: not ready (wait, then unreadable after the timeout), never "no boss" (Task 1, Task 2).
- `_dungeonID` disagreeing with the arena in `_roomID`, `None`, 0 or above 10: not ready, never a crash and never a boss decision (Task 1).
- The reader failing mid-run and then recovering, and `stop()` called while a read is in flight: the watcher keeps going, clears the error on the next good read and joins (Task 4).
- The game restarting (pid changes) between two reads: the cached controller address is dropped and resolved again (Task 3).
- The X never leading back to the start screen, and 3 unreadable rooms in a row: the run stops with an error log instead of looping or shooting blind (Task 9, Task 10).

---

### Task 1: Room state

**Files:**
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/zobo_room/__init__.py` (empty for now; exports are added in Task 5)
- Create: `src-tauri/src-python/adb_auto_player/games/clash_of_critters/zobo_room/state.py`
- Test: `src-tauri/src-python/tests/games/clash_of_critters/test_zobo_state.py`

**Interfaces:**
- Produces: `RoomState` (frozen dataclass: `arena: int | None`, `room_id: str | None`, `unit_tids: tuple[int, ...]`, `read_at: float`) with `is_ready() -> bool`, `top_boss() -> int | None`, `has_top_boss() -> bool`; `arena_from_room_id(room_id: str | None) -> int | None`; `top_boss_for(arena: int) -> int`; constants `MAX_ARENA = 10`, `MAX_BOSS_ARENA = 8`, `BOSS_BASE = 2000`.

- [ ] **Step 1: Write the failing tests**

```python
def test_top_boss_for_clamps_at_8():
    assert [top_boss_for(a) for a in (1, 4, 8, 9, 10)] == [2001, 2004, 2008, 2008, 2008]


def test_arena_from_room_id():
    assert arena_from_room_id("30:627:8:5:2740") == 8
    assert arena_from_room_id("30:627:1:5:351") == 1
    assert arena_from_room_id(None) is None
    assert arena_from_room_id("garbage") is None


def state(arena=8, room="30:627:8:5:2740", tids=(1104, 2008), at=0.0):
    return RoomState(arena, room, tuple(tids), at)


def test_ready_needs_room_units_and_matching_arena():
    assert state().is_ready()
    assert not state(room=None).is_ready()
    assert not state(tids=()).is_ready()
    assert not state(arena=4).is_ready()  # stale _dungeonID
    assert not state(arena=0, room="30:627:0:5:1").is_ready()
    assert not state(arena=11, room="30:627:11:5:1").is_ready()
    assert not state(arena=None).is_ready()


def test_has_top_boss_only_when_ready():
    assert state().has_top_boss()
    assert not state(tids=(1104, 2007)).has_top_boss()
    assert not state(arena=4, tids=(2008,)).has_top_boss()  # not ready
    assert state(arena=9, room="30:627:9:5:1", tids=(2008,)).has_top_boss()
```

- [ ] **Step 2: Run to verify they fail**

Run: `uv run pytest src-python/tests/games/clash_of_critters/test_zobo_state.py -q` (from `src-tauri/`). Expected: FAIL, import error.

- [ ] **Step 3: Implement `state.py`** with the signatures above. `unit_tids` drops zero tids at construction by the reader, not here; `top_boss()` is `top_boss_for(arena)` when ready else `None`.

- [ ] **Step 4: Run to verify they pass.** Expected: 4 passed.

- [ ] **Step 5: Commit** (only if asked): `git add` the three files, message `feat: zobo room state`.

### Task 2: The leave/fight decision

**Files:**
- Create: `.../zobo_room/decision.py`
- Test: `.../tests/games/clash_of_critters/test_zobo_decision.py`

**Interfaces:**
- Consumes: `RoomState` from Task 1.
- Produces: `Phase` (`ENTERING`, `FIGHTING`), `Action` (`WAIT`, `FIGHT`, `LEAVE`, `UNREADABLE`), `Decision` (frozen: `action: Action`, `reason: str`), and `decide(state: RoomState | None, *, phase: Phase, now: float, entered_at: float, first_fresh_at: float | None, ready_timeout: float, max_age: float, error: bool) -> Decision`. `LEAVE` means "no boss, leave"; `UNREADABLE` means "leave and count it".

Rules, in this order. A state with `read_at < entered_at` is ignored (`None`). No state and no error: `WAIT` (watcher starting). Error and no usable state: `UNREADABLE`. `FIGHTING`: state older than `max_age` (`now - read_at`) or not ready: `UNREADABLE`; ready and top boss in room: `FIGHT`; ready and no boss: `LEAVE` ("boss gone"). `ENTERING`: not ready: `WAIT` until `now - first_fresh_at > ready_timeout` (clock counts from the first fresh state, `first_fresh_at is None` always `WAIT`), then `UNREADABLE`; ready: boss present `FIGHT`, else `LEAVE` ("no top boss").

- [ ] **Step 1: Write the failing tests** as one parametrized table over `(phase, state, now, first_fresh_at, error) -> action`, with `ready_timeout=8`, `max_age=8`, `entered_at=100`: no state and no error -> `WAIT`; no state with error -> `UNREADABLE`; state read at 99 (before entry) -> `WAIT`; `ENTERING` not ready at +3 s -> `WAIT`; `ENTERING` not ready at +9 s -> `UNREADABLE`; `ENTERING` ready with boss -> `FIGHT`; `ENTERING` ready without boss -> `LEAVE`; `ENTERING` with all-zero units (state with `unit_tids=()`) -> `WAIT`, then `UNREADABLE`, never `LEAVE`; `FIGHTING` boss present fresh -> `FIGHT`; `FIGHTING` boss gone -> `LEAVE`; `FIGHTING` state 9 s old -> `UNREADABLE`; `FIGHTING` with a boss that only has a future spawn (just a tid in the tuple) -> `FIGHT`.

- [ ] **Step 2: Run to verify they fail.** Expected: FAIL, import error.

- [ ] **Step 3: Implement `decide` and the enums** as specified; `reason` strings are short English log texts.

- [ ] **Step 4: Run to verify they pass.**

- [ ] **Step 5: Commit** (only if asked).

### Task 3: The RAM reader

**Files:**
- Create: `.../zobo_room/reader.py`
- Test: `.../tests/games/clash_of_critters/test_zobo_reader.py`

**Interfaces:**
- Consumes: `RoomState` (Task 1); `DeviceMemory`, `LuaState`, `detect_game_version`, `UnsupportedBuild` from `quick_formation`.
- Produces: `read_unit_tids(memory, addresses: Sequence[int], tid_key: int) -> list[int]` (two `prefetch` calls: all table heads, then all node arrays; returns the `_unitTid` of each table, 0 when absent); `find_key_pointer(memory, lua, table_address: int, name: str) -> int | None`; `class TrapRoomReader` with `__init__(self, shell: Shell, *, su: str = "su -c")`, `read(self) -> RoomState`, `environment(self) -> str` (e.g. `"game 0.53.1 (verified), abi x86_64"`; `"... (unverified)"` for a version not in the module constant `VERIFIED_VERSIONS = ("0.53.1",)`, which is still tried), `close(self) -> None`.

Behaviour of `read()`: attach (a changed pid drops the cached `LuaState`, controller address and `tid_key`); resolve `_G.ed.TrapBattleController` once per pid (a full decode of `ed`, ~20 s; a faster key lookup is allowed); clear the page cache before each read; read the controller, `_model`, `_units`; a missing `_model` gives `RoomState(None, None, (), now)`; `_units` missing in a present model, or `_unitTid` not found in the first unit, raises `UnsupportedBuild` naming the field; zero tids are dropped; `read_at = time.monotonic()` taken at the start of the read.

- [ ] **Step 1: Write the failing tests** against a `FakeMemory` (dict of address to bytes implementing `prefetch(ranges)` and `read(addr, size)` and counting `prefetch` calls) with a helper `build_table(memory, address, node_address, entries)` that writes a Lua table head (byte 8 = type 5, byte 11 = log2 node count, node pointer at offset 24) and 24-byte nodes (value at 0, value tag at 8, key tag at 9, key pointer at 16):

```python
def test_read_unit_tids_batches_two_prefetches_and_reads_tids():
    memory, addresses, key = fake_units({101: 2008, 102: 1104, 103: 0})
    assert read_unit_tids(memory, addresses, key) == [2008, 1104, 0]
    assert memory.prefetch_calls == 2


def test_read_unit_tids_missing_key_gives_zero():
    memory, addresses, key = fake_units({101: 2008}, with_tid_key=False)
    assert read_unit_tids(memory, addresses, key) == [0]


def test_find_key_pointer_returns_the_interned_string_address(): ...  # fake lua.string(ptr) -> "_unitTid"; asserts pointer equals the node's key pointer
```

and a test of `TrapRoomReader.read()` with injected fakes (`DeviceMemory`/`LuaState` replaced by monkeypatching the names in `reader`): a changed pid re-resolves the controller (resolver call count 2), a missing `_units` raises `UnsupportedBuild` with `_units` in the message, a missing `_model` returns an unready state.

- [ ] **Step 2: Run to verify they fail.** Expected: FAIL, import error.

- [ ] **Step 3: Implement `reader.py`**: node parsing as in the tests (value tag `& 15 == 3` integer read as `<q`; key tag `& 15 == 4` string), `read_unit_tids` as above, `TrapRoomReader` as above. Keep `environment()` cheap and call it once per run.

- [ ] **Step 4: Run to verify they pass.**

- [ ] **Step 5: Live check (read only).** With the game in a room, run the reader once from `src-tauri/` with `uv run python -c` calling `TrapRoomReader(shell).read()` through the adb binary of `%LOCALAPPDATA%\CocAutoPlayer\binaries\adb.exe`; expected: a ready `RoomState` whose `room_id` third part equals `arena`, and a scan time of about 3 s or less. Record the first-resolve time in the task notes.

- [ ] **Step 6: Commit** (only if asked).

### Task 4: The watcher thread

**Files:**
- Create: `.../zobo_room/watcher.py`
- Test: `.../tests/games/clash_of_critters/test_zobo_watcher.py`

**Interfaces:**
- Consumes: any object with `read() -> RoomState` (`Reader` protocol).
- Produces: `class RoomWatcher` with `__init__(self, reader, *, retry_seconds: float = 2.0)`, `start()`, `stop()` (sets the stop event and joins, timeout 10 s), `latest() -> RoomState | None`, `last_error -> Exception | None` (property, cleared by the next good read), `has_reported -> bool` (property, true after the first state or first error). The thread is a daemon; a failed read is stored and retried after `retry_seconds`; a good read is stored back to back.

- [ ] **Step 1: Write the failing tests** with a scripted fake reader (a list of states and exceptions, then blocks on an `Event`):

```python
def test_latest_is_none_until_first_read_and_has_reported_flips(): ...
def test_error_is_kept_then_cleared_by_the_next_good_read(): ...
def test_reader_recovers_after_exceptions_and_keeps_polling(): ...
def test_stop_while_a_read_is_in_flight_joins(): ...  # reader blocked on an Event; stop() returns once released
def test_stop_is_idempotent_and_start_twice_is_a_no_op(): ...
```

Use `threading.Event` handshakes, no `sleep` based timing.

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement `RoomWatcher`** with a lock around the stored state/error; the retry wait is `stop_event.wait(retry_seconds)` so `stop()` is prompt.

- [ ] **Step 4: Run to verify they pass.**

- [ ] **Step 5: Commit** (only if asked).

### Task 5: Package exports, README and the `status` command

**Files:**
- Modify: `.../zobo_room/__init__.py` (export `RoomState`, `Phase`, `Action`, `Decision`, `decide`, `top_boss_for`, `TrapRoomReader`, `RoomWatcher`)
- Create: `.../zobo_room/__main__.py`, `.../zobo_room/README.md`
- Test: `.../tests/games/clash_of_critters/test_zobo_status.py`

**Interfaces:**
- Consumes: Tasks 1, 3.
- Produces: `format_status(environment: str | None, state: RoomState | None, error: str | None) -> str` (in `__main__.py`), and the CLI `python -m zobo_room status --adb <path> --serial <host:port>` (default serial `127.0.0.1:7555`, like `quick_formation`), read only, never taps.

`format_status` lines, in this order: `Game: <environment>`, `Reader: OK` or `Reader: ERROR <error>`, `Arena: <n>` or `Arena: none`, `Room: <id>` or `Room: none`, `Top boss <tid>: IN ROOM` / `Top boss <tid>: not in room`, `Bosses in room: <sorted tids >= 2001>`, `Verdict: works` (state ready) / `Verdict: not in a room, enter one and run again` (reader OK, state not ready) / `Verdict: cannot read` (error).

- [ ] **Step 1: Write the failing tests** for the three verdicts and the line order with exact strings, e.g. a ready arena-8 state with tids `(1104, 2008, 2005)` gives `Top boss 2008: IN ROOM` and `Bosses in room: [2005, 2008]`.

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement `format_status`, the CLI (`argparse`, shell = `subprocess.check_output([adb, "-s", serial, "shell", command])`) and the `__init__` exports.** `README.md` documents the RAM path, the verified game versions, the `status` command and the other-machine notes of the spec (one page).

- [ ] **Step 4: Run to verify they pass.** Then, with the game in a room, run `python -m zobo_room status --adb <adb> --serial 127.0.0.1:5555` from `games/clash_of_critters/` with the system Python (no pydantic) and confirm `Verdict: works`.

- [ ] **Step 5: Commit** (only if asked).

### Task 6: Settings

**Files:**
- Modify: `.../clash_of_critters/settings.py` (add `ZoboHuntSettings`, add `zobo_hunt` to `Settings`)
- Modify: `src-tauri/settings/ClashOfCritters.toml` (add the `[zobo_hunt]` section with the defaults, mirroring the other sections)
- Test: `.../tests/games/clash_of_critters/test_zobo_settings.py`

**Interfaces:**
- Produces: `ZoboHuntSettings` with `room_ready_timeout_seconds: float = 8`, `max_state_age_seconds: float = 8`, `hold_seconds: float = 1`, each a `Field` with a title and description, bounded (`room_ready_timeout_seconds` 1-60, `max_state_age_seconds` 2-60, `hold_seconds` 0.5-5) using the `Annotated` alias style of the other settings; `Settings.zobo_hunt` titled `Săn Bắn Zobo`.

- [ ] **Step 1: Write the failing tests**: defaults are 8, 8, 1; values outside the bounds raise `ValidationError`; the TOML default file loads into `Settings` with the same defaults.

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement the model, the `Settings` field and the TOML section.**

- [ ] **Step 4: Run `test_zobo_settings.py` and `test_rally_settings.py` to verify they pass** (the second guards the shared `Settings`).

- [ ] **Step 5: Commit** (only if asked).

### Task 7: Templates and sample screens

**Files:**
- Create: `.../clash_of_critters/templates/zobo_hunt_arena_next.png` (the ">" button, right of the arena name, about x 895-1015, y 1080-1200), `zobo_hunt_arena_prev.png` (the "<" button, about x 65-185, same rows), `zobo_hunt_title_vienzobo.png` (the word "Vienzobo" of the arena name strip, about y 1115-1165; not the "Đấu Trường" prefix and not the multiplier)
- Create: `.../tests/games/clash_of_critters/data/zobo-1.png` (start screen on Vienzobo, only "<"), `zobo-2.png` (start screen on Ostenzobo, both arrows), `zobo-3.png` (a room, the Trozobo arena with the X), `zobo-4.png` (a room, Nicozobo)
- Test: `.../tests/games/clash_of_critters/test_zobo_templates.py`

**Interfaces:**
- Produces: template file names (constants are defined in Task 8): `zobo_hunt_arena_next.png`, `zobo_hunt_arena_prev.png`, `zobo_hunt_title_vienzobo.png`.

- [ ] **Step 1: Capture.** Cut the crops from real 1080x1920 captures (`adb-screenshot` skill); the four sample screens already exist from the live session in `C:\Users\anhlt\AppData\Local\Temp\claude\s\419681344319\scratchpad\` (`screen4.png`, `screen5.png`, `screen.png`, `screen2.png`) and are copied to `zobo-1..4.png`; take new captures if that folder is gone. Never crop the dynamic multiplier or the player rows.

- [ ] **Step 2: Write the failing tests** with the matching helper of `test_rally_templates.py` (threshold 0.9): the title matches `zobo-1.png` and not `zobo-2.png`; the next arrow matches `zobo-2.png` and not `zobo-1.png`; the prev arrow matches both; `zobo_hunt_arena_close.png` matches `zobo-3.png` and `zobo-4.png`; `zobo_hunt_start_button.png` matches `zobo-1.png` and `zobo-2.png` and neither room.

- [ ] **Step 3: Run to verify they fail** (templates missing) and then pass after Step 1's files exist.

- [ ] **Step 4: Commit** (only if asked).

### Task 8: Arena choice

**Files:**
- Create: `.../clash_of_critters/zobo_hunt.py` (`ZoboHuntMixin`, all zobo constants moved here from `main.py`)
- Test: `.../tests/games/clash_of_critters/test_zobo_hunt_flow.py` (shared fixture `bot` like `test_artifact_adventure.py`: `object.__new__(ClashOfCritters)` with `find_any_template`, `wait_for_template`, `tap`, `hold`, `open_eyes`, `get_settings` mocked, `sleep` patched)

**Interfaces:**
- Produces: constants `ZOBO_HUNT_ICON`, `ZOBO_HUNT_START_BUTTON`, `ZOBO_HUNT_ARENA_CLOSE`, `ZOBO_HUNT_RAGE_BUTTON`, `ZOBO_HUNT_TARGET_LOCK_BUTTON`, `ZOBO_HUNT_ARENA_NEXT`, `ZOBO_HUNT_ARENA_PREV`, `ZOBO_HUNT_TITLE_VIENZOBO`, `_ZOBO_HUNT_BUFF_LOG`, `_ZOBO_HUNT_HOLD_POINT = Point(540, 950)`, `_MAX_ARENA_PAGES = 12`, `_PAGE_SETTLE_SECONDS = 0.5`; `ZoboHuntMixin._choose_zobo_arena(self) -> bool` (True when the page left on screen shows the start button).

Algorithm: on the start screen, if the Vienzobo title shows and the start button shows: return True. Otherwise tap the next arrow while it shows and the title does not (at most `_MAX_ARENA_PAGES`, `_PAGE_SETTLE_SECONDS` after each tap); a page with the title and the start button returns True. If Vienzobo cannot be entered: tap next until the arrow is gone (last page), then tap prev while the start button is missing and the prev arrow shows; start button found returns True; else log an error and return False.

- [ ] **Step 1: Write the failing tests** with scripted `find_any_template` results: already on Vienzobo with the start button taps nothing and returns True; Vienzobo two pages ahead taps next twice then True; Vienzobo page visible without a start button (locked) falls back to the last page, then back with prev until a start button shows; no page with a start button returns False; never more than `_MAX_ARENA_PAGES` taps.

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement the mixin skeleton and `_choose_zobo_arena`** (move the zobo constants out of `main.py`, which imports what it still needs).

- [ ] **Step 4: Run to verify they pass.**

- [ ] **Step 5: Commit** (only if asked).

### Task 9: Entering, fighting and leaving one room

**Files:**
- Modify: `.../clash_of_critters/zobo_hunt.py`
- Test: `.../tests/games/clash_of_critters/test_zobo_hunt_flow.py`

**Interfaces:**
- Consumes: `decide`, `Phase`, `Action`, `RoomWatcher`, `RoomState` (Tasks 1, 2, 4); settings (Task 6); `_choose_zobo_arena` (Task 8).
- Produces: `RoomOutcome` (frozen dataclass: `arena: int | None`, `had_boss: bool`, `unreadable: bool`, `reason: str`, `seconds: float`); `ZoboHuntMixin._enter_zobo_room(self, watcher: RoomWatcher, *, first: bool) -> float` (returns the monotonic time of the tap on "Bắt Đầu Ngay"); `_play_zobo_room(self, watcher: RoomWatcher, entered_at: float) -> RoomOutcome`; `_leave_zobo_room(self) -> bool`.

Behaviour. Enter: wait for the start button; on `first` log and sleep `_START_SCREEN_WAIT_SECONDS`; wait (sleep 1 s steps, at most 60 s) until `watcher.has_reported`; tap the start button; wait for `ZOBO_HUNT_ARENA_CLOSE` (timeout 15 s, `GameTimeoutError` text "Zobo Hunt room did not open."). Play: loop `decide(...)` with `phase` `ENTERING` until the first `FIGHT`, then `FIGHTING`; track `first_fresh_at` (first state with `read_at >= entered_at`); `WAIT`: `_tap_common_button()` then sleep `_ZOBO_POLL_SECONDS = 0.2`; `FIGHT`: tap each buff whose label shows (`_ZOBO_HUNT_BUFF_LOG`), then `hold(_ZOBO_HUNT_HOLD_POINT, duration=settings.zobo_hunt.hold_seconds, log=False)`, no common-button check between holds; `LEAVE`/`UNREADABLE`: return the outcome (`unreadable` true for `UNREADABLE`). The arena X not seen for `_ARENA_GONE_SECONDS = 10` returns reason `"room closed"`. Never shoot or press a buff before the first `FIGHT`. Leave: up to 5 times tap the X (when found), sleep 2 s, return True as soon as the start button shows; False after the fifth.

- [ ] **Step 1: Write the failing tests** with a `FakeWatcher` (`latest()`, `last_error`, `has_reported`) scripted per call:

```python
def test_no_hold_and_no_buff_before_a_top_boss_is_read(
    bot,
): ...  # ready state without boss -> LEAVE, hold not called
def test_boss_present_presses_ready_buffs_then_holds_with_setting(
    bot,
): ...  # taps rage+lock once each, hold(duration=1)
def test_running_buffs_are_not_tapped(
    bot,
): ...  # labels absent -> no tap, hold still called
def test_boss_gone_leaves_at_once(
    bot,
): ...  # FIGHT then LEAVE, outcome.had_boss is True, reason "boss gone"
def test_unreadable_state_leaves_and_flags_outcome(
    bot,
): ...  # FakeWatcher.last_error set -> outcome.unreadable
def test_first_room_waits_for_the_player_and_later_rooms_do_not(bot): ...
def test_start_is_not_pressed_before_the_watcher_reported(
    bot,
): ...  # has_reported False twice, then True
def test_room_not_ready_within_timeout_is_unreadable(
    bot,
): ...  # all-zero units for 9 s of fake clock
def test_arena_x_missing_ten_seconds_returns_room_closed(bot): ...
def test_leave_retries_x_until_start_screen_then_true(bot): ...
def test_leave_returns_false_after_five_attempts(bot): ...  # start button never shows
```

Use a patched `monotonic` clock like `_run_hunt` in `test_artifact_adventure.py`.

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement the three methods and `RoomOutcome`** as specified.

- [ ] **Step 4: Run to verify they pass.**

- [ ] **Step 5: Commit** (only if asked).

### Task 10: The room loop, wiring and removal of the old loop

**Files:**
- Modify: `.../clash_of_critters/zobo_hunt.py` (`_zobo_hunt`, `format_zobo_summary`)
- Modify: `.../clash_of_critters/main.py` (class bases `ZoboHuntMixin`; `zobo_hunt` command body becomes `self._zobo_hunt()`; delete `_start_zobo_hunt`, `_run_zobo_hunt` and the moved constants)
- Modify: `.../tests/games/clash_of_critters/test_artifact_adventure.py` (delete the Zobo Hunt section, lines 333-399; its behaviours are replaced by `test_zobo_hunt_flow.py`)
- Modify: `.../clash_of_critters/CLAUDE.md` (the Zobo Hunt paragraph of "Events Category Rules" and the patch-zip file list: add `zobo_hunt.py` and the `zobo_room/` package)
- Test: `.../tests/games/clash_of_critters/test_zobo_hunt_flow.py`

**Interfaces:**
- Consumes: Tasks 3, 4, 8, 9.
- Produces: `ZoboHuntMixin._zobo_hunt(self) -> None`; `format_zobo_summary(rooms: int, rooms_with_boss: int, unreadable_rooms: int) -> str`.

`_zobo_hunt`: `open_eyes(device_streaming=False)`; build `TrapRoomReader(lambda cmd: self.device.d.shell(cmd, encoding=None))` and a `RoomWatcher`, `start()` it, log `reader.environment()` once; if the arena X is already on screen play the current room (`entered_at = monotonic()`), else open the event (pinball screen, icon, start screen, as the old `_start_zobo_hunt`); then loop: `_choose_zobo_arena()` (False: error log, stop), `_enter_zobo_room`, `_play_zobo_room`, `_leave_zobo_room()` (False: error log "the X did not lead back to the start screen", stop), log one line per room (arena, seconds, boss yes/no, reason), count rooms; `unreadable` rooms in a row reach 3: log an error with the Vietnamese root how-to of `deploy.py` (KernelSU > Superuser > Shell) and the last watcher error text, stop. `finally`: `watcher.stop()` and log `format_zobo_summary(...)`. A `RootUnavailable` or `UnsupportedBuild` from the reader arrives as the watcher's `last_error` and takes the same path.

- [ ] **Step 1: Write the failing tests**:

```python
def test_three_unreadable_rooms_in_a_row_stop_the_run(
    bot,
): ...  # error log mentions root, watcher.stop called
def test_a_readable_room_resets_the_unreadable_counter(bot): ...
def test_leave_failure_stops_the_run_with_an_error_log(bot): ...
def test_arena_choice_failure_stops_the_run(bot): ...
def test_already_in_arena_skips_opening_the_event(bot): ...
def test_loop_enters_a_new_room_after_leaving_and_only_the_first_waits(bot): ...
def test_watcher_is_stopped_even_when_a_step_raises(bot): ...
def test_summary_text():
    assert (
        format_zobo_summary(5, 2, 1)
        == "Zobo Hunt: 5 phòng, 2 phòng có boss, 1 phòng không đọc được."
    )


def test_zobo_hunt_command_is_registered_in_events_category(): ...  # COMMAND_REGISTRY / GUI metadata label "Săn Bắn Zobo"
```

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement `_zobo_hunt` and `format_zobo_summary`, wire `main.py`, delete the old methods, constants and tests, update `CLAUDE.md`.** Make sure nothing else imports the removed `main.ZOBO_*` names (Grep before deleting).

- [ ] **Step 4: Run the changed and related test files to verify they pass:** `test_zobo_hunt_flow.py`, `test_zobo_state.py`, `test_zobo_decision.py`, `test_zobo_reader.py`, `test_zobo_watcher.py`, `test_zobo_status.py`, `test_zobo_settings.py`, `test_zobo_templates.py`, `test_artifact_adventure.py`, `test_rally_command.py`. Show every pass count. Then `uvx ruff check --fix` and `uvx ruff format` from the repo root.

- [ ] **Step 5: Commit** (only if asked).

### Task 12: Shot limit per room

Spec: section "Shot limit per room". Added after Task 10; Task 11 (live acceptance) runs after it.

**Files:**
- Modify: `.../clash_of_critters/zobo_room/state.py` (`RoomState.bullets`, `BULLET_COST`, `ARENA_MAGNI`, `shot_cost`, `shots_fired`)
- Modify: `.../clash_of_critters/zobo_room/reader.py` (read the balance, cache the entry address per game pid)
- Modify: `.../clash_of_critters/zobo_room/__main__.py` (status line `Bullets:`), `zobo_room/README.md`, `__init__.py` exports if needed
- Modify: `.../clash_of_critters/settings.py` and `src-tauri/settings/ClashOfCritters.toml` (`max_shots_per_room`, default 6)
- Modify: `.../clash_of_critters/zobo_hunt.py` (`_play_zobo_room`, `RoomOutcome.shots`, per-room log line, one warning when the baseline is unreadable)
- Modify: `.../clash_of_critters/CLAUDE.md` (the Zobo paragraph: the shot limit and its imprecision)
- Test: `test_zobo_state.py`, `test_zobo_reader.py`, `test_zobo_status.py`, `test_zobo_settings.py`, `test_zobo_hunt_flow.py`

**Interfaces:**
- Produces in `state.py`: `BULLET_COST = 1`; `ARENA_MAGNI = (1, 2, 5, 10, 20, 50, 100, 200, 500, 1000)`; `RoomState.bullets: int | None = None` (last field, default None so existing constructors still work); `shot_cost(arena: int) -> int | None` (`BULLET_COST * ARENA_MAGNI[arena - 1]`, None outside 1..10); `shots_fired(start: int | None, now: int | None, arena: int | None) -> int | None` (`max(0, start - now) // cost`, None when any input is None or the arena has no cost).
- Reader: `TrapRoomReader.read()` fills `RoomState.bullets` from `_G.ed.Mvc.AppFacade` -> `instanceMap['lua_core']` (class field found through the parent classes `super`, `super1`, `__supers`, `Supers`, depth 4 at most) -> `.model.proxyMap['ed.PlayerAssetModel'].insideModel.insideMap[110008001].amount`. Cache the address of the entry table per game pid (like the controller address); a failed or malformed lookup leaves `bullets` None (never raises, never changes `is_ready()`), and the failure is remembered per pid so the walk is not retried every scan (retried after the game restarts).
- Settings: `ZoboHuntSettings.max_shots_per_room: int = 6`, bounds 1-1000, `Annotated` alias style, Vietnamese title/description like the neighbours; TOML `[zobo_hunt]` gets `max_shots_per_room = 6`.
- Play loop: `RoomOutcome.shots: int | None = None` (new last field with default); the baseline is `bullets` of the first state read with `bullets is not None` while `phase` is ENTERING (before the first FIGHT); in FIGHTING, before any buff or hold of a pass, `shots = shots_fired(baseline, state.bullets, state.arena)`; `shots is not None and shots >= settings.zobo_hunt.max_shots_per_room` returns `RoomOutcome(..., had_boss=True, unreadable=False, reason="shot limit", shots=shots)`. No baseline: the cap is off and ONE warning "bullet balance unreadable: shot limit off" is logged per run (not per room). The per-room log line ends with `, shots N` when known.

- [ ] **Step 1: Write the failing tests** (names are binding):

```python
def test_shot_cost_follows_the_arena_multiplier(): ...  # 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000; arena 0 and 11 -> None
def test_shots_fired_divides_the_balance_drop_by_the_cost(): ...  # (114241, 114185, 1) == 56; (1_000_000, 998_800, 8) == 6; drop < 0 -> 0; any None -> None
def test_room_state_bullets_default_is_none(): ...
def test_reader_reads_the_bullet_balance(): ...  # fake Lua heap / fake LuaState as in test_zobo_reader.py: bullets == amount
def test_reader_leaves_bullets_none_when_the_path_is_missing(): ...  # no raise, is_ready unchanged, walk not repeated on the next read
def test_status_shows_the_bullet_line(): ...  # "Bullets: 114241" and "Bullets: unreadable", still the last line
def test_max_shots_default_and_bounds(): ...  # 6; 0 and 1001 raise ValidationError; 1 and 1000 accepted; the TOML loads 6
def test_six_shots_with_the_boss_alive_leave_with_reason_shot_limit(
    bot,
): ...  # arena 1 cost 1: balance 100 -> 94 => leave, no hold after, outcome.shots == 6
def test_shot_limit_follows_the_setting(
    bot,
): ...  # max_shots_per_room = 3 leaves at 3, not at 6
def test_shot_limit_uses_the_arena_cost(
    bot,
): ...  # arena 8: 6 shots = 1200 bullets; 1199 does not leave, 1200 does
def test_fewer_shots_keep_fighting(
    bot,
): ...  # balance drop 5 -> still FIGHT, buffs and hold as before
def test_unreadable_balance_never_limits_and_warns_once_per_run(
    bot,
): ...  # bullets None in every state, two rooms, exactly one warning
def test_shot_limit_room_is_left_and_a_new_room_entered(
    bot,
): ...  # loop: reason shot limit is not unreadable, counts as a room with boss, next room entered
```

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement** state, reader (+ status line, README line), settings (+ TOML), play loop and log line, CLAUDE.md paragraph. States built without `bullets` (None) behave exactly as before, so the old tests keep their meaning.

- [ ] **Step 4: Run the changed and related files** from `src-tauri/`: `test_zobo_state.py test_zobo_decision.py test_zobo_reader.py test_zobo_watcher.py test_zobo_status.py test_zobo_settings.py test_zobo_templates.py test_zobo_hunt_flow.py test_artifact_adventure.py test_rally_command.py test_coc_patch_packages.py`; show every pass count; then `uvx ruff check --fix` and `uvx ruff format` from the repo root.

- [ ] **Step 5: Read-only live check** (allowed, no taps): run `python -m zobo_room status --adb "<adb>" --serial 127.0.0.1:5555` from `games/clash_of_critters/` with the bare system `python`; paste the `Bullets:` line in the report (it must match the HUD number within the K rounding).

- [ ] **Step 6: Commit** (only if asked).

### Task 13: Fast scan, settled unit list, honest staleness

Live trace 2026-12-05 (user: "mỗi lần vào có vẻ hơi mất thời gian", "có lần boss xuất hiện nhưng vẫn ko buff", "giảm thời gian quét RAM xuống thấp nhất có thể"): a scan costs 3.7-4.9 s in a room (about 10 serial adb round trips); `read_at` is the scan START so the newest state is about 9 s old just before the next scan lands (`max_state_age_seconds` 8 => "state too old", boss 2008 room left with 0 shots); the `_units` list grows 18 -> 42 -> 48 over about 9 s so "no top boss" was declared on a partial list; a transient `UnsupportedBuild: a _units entry is not a table` during a room transition made the room "memory unreadable". The user chose option B: wait for the unit list to settle before declaring "no top boss"; a boss in the list is acted on at once.

Profile 2026-12-05 (read-only, `profile_scan.py`): a warm scan is 11 adb calls of ~0.17 s each = 1.9 s, Python decode is 0.05 s, so the cost is the per-call process spawn plus `su`, not the data. The user asked to keep the RAM connection open: a persistent root shell removes the spawn (plain `adb shell` 0.03 s vs `su -c` 0.13 s per call), and `prefetch_known` cuts the number of calls. Target: warm scan about 0.2-0.5 s.

**Files:**
- Create: `.../clash_of_critters/quick_formation/rootshell.py` (`PersistentRootShell`)
- Modify: `.../clash_of_critters/quick_formation/memory.py` (touched-run recording + `prefetch_known`, optional persistent session)
- Modify: `.../zobo_room/state.py`, `decision.py`, `watcher.py`, `reader.py`
- Modify: `.../clash_of_critters/settings.py`, `src-tauri/settings/ClashOfCritters.toml`, `zobo_hunt.py`, `CLAUDE.md` (Zobo paragraph), `zobo_room/README.md`
- Modify: `main.py` (the `zobo_hunt` command description is stale)
- Test: `test_zobo_state.py`, `test_zobo_decision.py`, `test_zobo_reader.py`, `test_zobo_watcher.py`, `test_zobo_settings.py`, `test_zobo_hunt_flow.py`, plus the quick_formation memory test file that already covers `DeviceMemory` (find it with Glob)

**Interfaces:**
- `DeviceMemory`: `clear_cache()` additionally keeps a list of the `(address, size)` runs that `read`/`prefetch` requested since the last `clear_cache()` (de-duplicated, capped at 4096 runs) and moves it to `known_runs` (a property returning a tuple); `prefetch_known(runs: Iterable[tuple[int, int]]) -> None` is `prefetch` for runs from an earlier scan. No behavior change for other callers.
- `PersistentRootShell(adb_path: str, serial: str, *, su: str = "su")` in `quick_formation/rootshell.py`: `__call__(command: str) -> bytes` has the `Shell` signature but runs the command inside ONE long-lived `adb -s <serial> shell` process kept open with stdin/stdout pipes (start `su`, write the command, then `echo` a unique sentinel line with the exit marker, read stdout until the sentinel, return the bytes before it); thread-safe (a lock, one command at a time); a per-command timeout (60 s like the CLI); on a broken pipe, EOF, timeout or a dead process it kills the process, starts a fresh one and retries the command ONCE, then raises `RuntimeError`; `close()` kills the process and is idempotent and also runs from `__exit__`; never writes to the game. The caller still passes the SAME text commands as today (`DeviceMemory` already wraps them as `su -c "..."`: when the session is already root, `DeviceMemory` is built with `su=""`-style passthrough or the session strips the `su -c "` wrapper: pick one and test it; do not double-wrap). If the persistent shell cannot start or answer its first command (`echo ok`), the factory `make_shell(adb_path, serial)` returns a plain per-call shell function instead (today's behavior) and logs one warning, so nothing gets worse.
- Wiring: `zobo_room/__main__.py` (status CLI) and the bot's reader construction in `zobo_hunt.py` build the shell through `make_shell(...)`; the bot closes it when the run ends (in the `finally` that already stops the watcher). Use the adb path and serial the bot already uses to talk to the device (find them in `zobo_hunt.py`/the game's device object; the CLI keeps `--adb`/`--serial`).
- `TrapRoomReader.read()`: after `attach` and the one-time resolves, call `self._memory.clear_cache()` then `self._memory.prefetch_known(previous_runs)` (the `known_runs` captured by the previous scan of this pid; nothing on the first scan, after a pid change, or after any exception) BEFORE decoding. Decoding stays the normal pointer-chasing code reading fresh pages, so a changed pointer only costs the normal extra fetch: correctness never depends on the cached addresses. `RoomState.read_at` stays the scan START (freshness against `entered_at` must not be fooled by pre-entry data); `RoomState` gets `completed_at: float | None = None` (last field, after `bullets`) set to `time.monotonic()` at the END of the scan, and `RoomState.finished_at() -> float` returning `completed_at` or `read_at` when None.
- `decision.decide(...)`: gets `unit_stable_for: float` (seconds the current unit tid set has been unchanged, 0.0 when unknown) and `settle_seconds: float`, `boss_wait_max: float`. FIGHTING: staleness uses `now - state.finished_at() > max_age`. ENTERING with a ready state: top boss => FIGHT "top boss in room" at once; no top boss => `LEAVE "no top boss"` only when `unit_stable_for >= settle_seconds` or `now - first_fresh_at >= boss_wait_max`; otherwise `WAIT "unit list still changing"`. FIGHTING keeps "boss gone" immediate.
- `RoomWatcher`: `error_count` property (consecutive failed reads, 0 after a good read); `DEFAULT_RETRY_SECONDS` 2.0 -> 0.3.
- `zobo_hunt.py` play loop: tracks `units_key = tuple(sorted(state.unit_tids))` of the latest fresh state and `units_changed_at` (the `finished_at()` of the first state with that key), passes `unit_stable_for = latest.finished_at() - units_changed_at`; the decision's `error` is `watcher.error_count >= _MAX_TRANSIENT_ERRORS` (constant 3) instead of `last_error is not None`; leave: after tapping X poll for the start button every `_LEAVE_POLL_SECONDS` (0.3) up to `_LEAVE_SLEEP_SECONDS` (2) per attempt instead of one blind 2 s sleep.
- Settings (`ZoboHuntSettings`, `Annotated` alias style, Vietnamese title/description like the neighbours, TOML `[zobo_hunt]`): `unit_settle_seconds` default 2.0 bounds 0.5-10; `boss_wait_max_seconds` default 10.0 bounds 2-30. `max_state_age_seconds` keeps 8 (now measured from scan completion).

- [ ] **Step 1: Write the failing tests** (names are binding):

```python
def test_memory_records_runs_and_exposes_them_after_clear_cache(): ...  # known_runs holds the runs read before clear_cache, de-duplicated, capped
def test_prefetch_known_fetches_all_runs_in_one_adb_call(): ...  # one shell call for <= the batch limit; later read() of those runs makes no call
def test_reader_prefetches_the_previous_scan_runs_before_decoding(): ...  # second scan: first device call is the batched known-runs fetch; result equals a cold scan
def test_reader_stays_correct_when_the_cached_runs_are_stale(): ...  # unit table moved / new unit: state equals what a cold scan returns
def test_reader_forgets_known_runs_on_error_and_on_pid_change(): ...
def test_persistent_shell_runs_many_commands_in_one_process(): ...  # fake process pair: 3 commands, 1 spawn, outputs separated by the sentinel
def test_persistent_shell_returns_binary_safe_output_and_survives_blank_lines(): ...
def test_persistent_shell_restarts_once_after_a_broken_pipe(): ...  # command succeeds after one respawn; second failure raises RuntimeError
def test_persistent_shell_times_out_and_kills_the_process(): ...
def test_persistent_shell_close_is_idempotent(): ...
def test_make_shell_falls_back_to_the_per_call_shell_when_the_session_fails(): ...  # warning logged once
def test_state_completed_at_defaults_to_read_at(): ...
def test_state_finished_at_uses_completed_at(): ...
def test_fighting_staleness_uses_completion_time(): ...  # read_at 10 s old but finished 3 s ago, max_age 8 => FIGHT; finished 9 s ago => UNREADABLE "state too old"
def test_boss_in_a_partial_list_fights_at_once(): ...
def test_no_boss_waits_while_the_unit_list_is_changing(): ...  # unit_stable_for 0.5 < settle 2, first_fresh 3 s ago => WAIT "unit list still changing"
def test_no_boss_leaves_when_the_list_is_stable(): ...  # unit_stable_for 2.0 => LEAVE "no top boss"
def test_no_boss_leaves_at_the_wait_cap(): ...  # unit_stable_for 0, now - first_fresh_at == boss_wait_max => LEAVE "no top boss"
def test_watcher_error_count_counts_consecutive_failures_and_resets(): ...
def test_one_transient_read_error_does_not_make_the_room_unreadable(
    bot,
): ...  # error_count 1 then a good state => the room is played normally
def test_three_consecutive_errors_make_the_room_unreadable(
    bot,
): ...  # reason "memory unreadable"
def test_boss_arriving_after_the_first_scan_is_fought(
    bot,
): ...  # scans: 18 units no boss, 42 units no boss, 48 units with the top boss => buffs pressed, not left
def test_stable_list_without_boss_leaves_after_settle_seconds(
    bot,
): ...  # frozen clock
def test_leave_returns_as_soon_as_the_start_button_shows(
    bot,
): ...  # no 2 s blind sleep when the button shows at the first poll
def test_settle_settings_defaults_and_bounds(): ...  # 2.0 / 10.0; 0.4 and 10.1 raise; 9.9 ok; 1 and 31 raise for boss_wait_max; the TOML loads both
```

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement** the interfaces above; fix the stale `zobo_hunt` command description in `main.py` to say it only fights when the top boss is in the room and leaves otherwise. Old tests that build `RoomState`/call `decide` keep meaning through defaults (`unit_stable_for` default 0.0 would change old no-boss tests: give `decide` the new keyword args defaults `unit_stable_for=float("inf")`, `settle_seconds=0.0`, `boss_wait_max=0.0` so unmodified callers keep the old immediate-leave behavior; the play loop passes real values).

- [ ] **Step 4: Run the changed and related files** from `src-tauri/`: the memory test file, `test_zobo_state.py test_zobo_decision.py test_zobo_reader.py test_zobo_watcher.py test_zobo_status.py test_zobo_settings.py test_zobo_templates.py test_zobo_hunt_flow.py test_artifact_adventure.py test_coc_patch_packages.py`; show every pass count; then `uvx ruff check --fix` and `uvx ruff format` from the repo root (do NOT leave other files reformatted: check `git status` afterwards).

- [ ] **Step 5: Read-only live timing** (allowed, no taps; MuMu is at 127.0.0.1:5555, adb `%LOCALAPPDATA%\CocAutoPlayer\binaries\adb.exe`): the scratchpad script `C:\Users\anhlt\AppData\Local\Temp\claude\s\419681344319\scratchpad\profile_scan.py` shows the BEFORE numbers (warm scan 11 calls, 1.9 s). Copy it to a new scratchpad file, switch it to `make_shell`, and print for 6 scans the total time, number of adb round trips (count `shell` calls or sentinel commands) and units; paste cold and warm durations in the report. Target: warm scan well under 1 s; report the real number even if the target is missed. Run it with `uv run python <script>` from `src-tauri/`.

- [ ] **Step 6: Commit** (only if asked).

### Task 14: Buff at once, fresh by room id, quiet loop

User (2026-12-05): detection of the boss and the buff press must be fast and accurate, or another player kills the boss first; RAM reading must stay continuous across leave and rejoin. Today the loop takes a screenshot (`find_any_template` for the X) before it looks at the watcher, `_fire` takes a screenshot per buff before tapping, and a state is "fresh" only when its scan STARTED after the tap, so the scan in flight at room entry is thrown away.

**Files:**
- Modify: `.../zobo_room/decision.py`, `.../clash_of_critters/zobo_hunt.py`, `.../quick_formation/rootshell.py`, `CLAUDE.md` (Zobo paragraph), `zobo_room/README.md`
- Already in place: `src-tauri/src-python/tests/games/clash_of_critters/data/zobo-5.png` (a real 1080x1920 in-room capture with both buff icons visible, Carthazobo arena 2)
- Test: `test_zobo_decision.py`, `test_zobo_hunt_flow.py`, `test_zobo_templates.py`, the quick_formation test file

**Interfaces:**
- `decision.decide(...)` gets `previous_room_id: str | None = None`. A state is fresh when `state.read_at >= entered_at` OR (`state.room_id` is set and `state.room_id != previous_room_id`). The play loop sets `first_fresh_at` the same way. `_play_zobo_room(watcher, entered_at, previous_room_id=None)` and the room loop remember the `room_id` of the last room played (None for the first room of a run) and pass it in.
- Buff points: constants `_RAGE_POINT` and `_TARGET_LOCK_POINT` (`Point`) in `zobo_hunt.py`, derived from the template matches on `data/zobo-5.png` (the lock icon is near (975, 1630)); a test pins that each constant lies inside the matched box of its template on that capture, so a template recrop cannot silently drift. On the FIRST FIGHT decision of a room, `_fire` taps both points at once (rage first, then lock, no screenshot before the taps) and then holds the fire point; on later FIGHT passes it keeps today's template-checked press. The room log line gets the latency: `buffs {S:.1f}s after the boss was read` where S = monotonic() at the first tap minus `state.finished_at()` of the state that triggered FIGHT (also kept in `RoomOutcome` as `buff_delay: float | None = None`, last field).
- Loop order: each pass reads `watcher.latest()` and decides FIRST; the X-visible screenshot check runs at most every `_ARENA_CHECK_SECONDS` (1.0) and never delays a FIGHT pass; `_ZOBO_POLL_SECONDS` stays 0.2.
- Task 13 minors: `PersistentRootShell.close()` kills the process without waiting for the command lock; the retry also catches `ValueError`; move the Task 13 tests above the `if __name__ == "__main__":` block in the quick_formation test file.

- [ ] **Step 1: Write the failing tests** (names are binding):

```python
def test_state_with_a_new_room_id_is_fresh_even_if_its_scan_started_before_entry(): ...  # read_at < entered_at, room_id != previous => decision acts on it
def test_state_with_the_previous_room_id_is_not_fresh(): ...  # same id, read_at < entered_at => WAIT "waiting for the first read"
def test_first_room_of_a_run_accepts_any_ready_state_with_a_room_id_after_entry(): ...  # previous None
def test_buff_points_lie_inside_the_template_matches_on_the_room_capture(): ...  # data/zobo-5.png, both buttons
def test_first_fight_pass_taps_both_buffs_before_any_screenshot(
    bot,
): ...  # tap order rage, lock; find_any_template not called before the taps
def test_later_fight_passes_press_only_visible_buffs(
    bot,
): ...  # template-checked as before
def test_buff_delay_is_logged_and_in_the_outcome(
    bot,
): ...  # frozen clock: state finished at t, first tap at t+0.4 => buff_delay == 0.4, log "buffs 0.4s after the boss was read"
def test_fight_pass_does_not_wait_for_the_arena_screenshot_check(
    bot,
): ...  # boss in the first state: first tap happens before any ARENA_CLOSE template lookup
def test_arena_check_runs_at_most_once_per_interval(
    bot,
): ...
def test_room_loop_passes_the_previous_room_id(
    bot,
): ...  # second room gets the first room's id
def test_close_does_not_wait_for_a_running_command(): ...
def test_retry_also_handles_value_error(): ...
```

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement** the interfaces. Defaults keep older tests meaningful.

- [ ] **Step 4: Run the changed and related files** from `src-tauri/`: `test_zobo_state.py test_zobo_decision.py test_zobo_reader.py test_zobo_watcher.py test_zobo_status.py test_zobo_settings.py test_zobo_templates.py test_zobo_hunt_flow.py test_artifact_adventure.py test_coc_patch_packages.py` and the quick_formation test file; show every pass count; ruff check/format on the CHANGED files only from the repo root, then `git status` to confirm no unrelated file changed.

- [ ] **Step 5: Commit** (only if asked).

### Task 15: Incremental unit read, lock-target exit, leftover lock buff

Live findings 2026-12-05 (arena 2 and 8, read-only RAM plus the user's authorized bot runs; also in the memory note `zobo-hunt-ram-findings`):

- In a room a scan still takes 2.3-5.4 s (30-50 NEW unit tables are decoded each scan; out of a room it is 0.45 s). Units keep their table address for their lifetime.
- `_G.ed.TrapBattleController._model._players[<player uid>]._lockTargetID` is the unit uid the Khóa Mục Tiêu buff aims at (0 = none). With the buff on, it aims at the top boss first (2002 in arena 2), switches to 2001 units when that boss dies or leaves, then to the next 2002 that arrives. Players have only `__instanceId` and `_lockTargetID` scalars: the own player is not marked. The observed own uid was 43331143 (account of the user) but it must be derived, not hard-coded.
- `TrapBattleController._isLockShooting` (~18.8 s) keeps firing after leaving the room and in the NEXT room (an arena 8 room right after an arena 2 lock burned 13 shots = 2600 bullets).
- User (2026-12-05): "chỉ bắn boss cao nhất" - stop spending bullets when the lock is no longer on the top boss; approved: (1) incremental unit read, (2) exit when the lock leaves the top boss, (3) do not carry a leftover lock buff into the next room.

**Files:**
- Modify: `.../zobo_room/reader.py`, `state.py`, `decision.py`, `.../zobo_hunt.py`, `.../settings.py`, `src-tauri/settings/ClashOfCritters.toml`, `zobo_room/__main__.py` (status lines), `zobo_room/README.md`, `.../clash_of_critters/CLAUDE.md` (Zobo paragraph: split long lines), `docs/superpowers/specs/2026-12-05-coc-zobo-hunt-boss-design.md` (section "Lock target and leftover buff")
- Test: `test_zobo_state.py`, `test_zobo_reader.py`, `test_zobo_decision.py`, `test_zobo_status.py`, `test_zobo_settings.py`, `test_zobo_hunt_flow.py`

**Interfaces:**
- `RoomState` gets two last fields, both default None: `lock_shooting: bool | None` (controller `_isLockShooting`) and `lock_target_tid: int | None` (the `_unitTid` of the unit in `_units` whose uid is the own player's `_lockTargetID`; None when the target is 0, the unit is not in `_units`, or the own player is unknown).
- Incremental read (reader.py): `TrapRoomReader` keeps a per-pid cache `uid -> (table address, tid)`. Each scan decodes `_units` (its key/value pairs give uid and table address), reuses the tid of every uid whose address is unchanged, reads head and node array only for NEW or moved uids (the two batched prefetches already used by `read_unit_tids`), and drops uids that left `_units`. The cache is cleared with the other per-pid state (pid change, `close()`, any exception) and `unit_tids` keeps meaning "tid of every non-zero unit".
- Own player: `resolve_self_uid(lua) -> int | None` in reader.py, resolved once per pid and cached, failure remembered per pid (never raises, never changes `is_ready()`). FIRST do a read-only research step on the live MuMu (127.0.0.1:5555, adb `%LOCALAPPDATA%\CocAutoPlayer\binaries\adb.exe`, no taps) to find where the account's player id lives (e.g. a field of a model in `_G.ed.Mvc.AppFacade` `instanceMap['lua_core'].model.proxyMap`, like the bullet balance path); confirm it equals a key of `_players` using the observed value 43331143 as the known candidate (the game may be on the start screen, then only the account side can be checked; a room is not needed to find the path). Record the path and evidence in the report. If no path is found, `resolve_self_uid` returns None, `lock_target_tid` stays None and the bot behaves as before (the exit rule below does nothing); say so in the report instead of guessing.
- Decision: `decide(...)` in FIGHTING, with a ready state that has the top boss: when `state.lock_shooting` is True and `state.lock_target_tid` is not None and `!= state.top_boss()` => `Decision(Action.LEAVE, "lock left the top boss")`. A None or 0 target never leaves (gaps between targets). Existing reasons and order unchanged.
- Play loop (`zobo_hunt.py`): the blind first-FIGHT taps skip the lock point when `state.lock_shooting` is True (a leftover buff is already running; Cuồng Nộ is still pressed). Before pressing "Bắt Đầu Ngay" in `_enter_zobo_room`, when settings `wait_for_lock_end` is True and `watcher.latest().lock_shooting` is True (read less than `max_state_age_seconds` ago), wait polling every 0.3 s until it is False or `_LOCK_DRAIN_MAX_SECONDS = 20` passed, logging once `Waiting for the lock buff to end.`; unknown (None) never waits.
- Settings (`ZoboHuntSettings`, `Annotated` alias style, Vietnamese title/description like the neighbours, TOML `[zobo_hunt]`): `wait_for_lock_end: bool = True` ("Chờ hết buff Khóa Mục Tiêu trước khi vào phòng mới").
- `zobo_room status` prints `Lock: shooting|idle|unknown, target tid N|none` as the last line after `Bullets:`.

- [ ] **Step 1: Write the failing tests** (names are binding):

```python
def test_room_state_lock_fields_default_to_none(): ...
def test_incremental_scan_reads_only_new_units(): ...  # fake memory with call counting: 2nd scan with 1 new uid makes at most 3 device calls, same unit_tids as a cold scan
def test_incremental_scan_drops_units_that_left(): ...
def test_incremental_scan_rereads_a_uid_whose_table_address_changed(): ...  # address reuse must not serve a stale tid
def test_unit_cache_is_cleared_on_pid_change_error_and_close(): ...
def test_reader_fills_lock_target_tid_from_the_own_player(): ...  # _lockTargetID -> tid through _units
def test_reader_lock_target_is_none_for_zero_missing_or_unknown_player(): ...
def test_reader_without_self_uid_still_reads_the_room(): ...  # resolve failure remembered, no raise, is_ready unchanged
def test_lock_moved_off_the_top_boss_leaves(): ...  # lock_shooting True, target 2001, top boss 2002 in room => LEAVE "lock left the top boss"
def test_lock_on_the_top_boss_keeps_fighting(): ...
def test_no_lock_target_keeps_fighting(): ...  # None and 0
def test_lock_idle_never_leaves_by_the_lock_rule(): ...
def test_first_fight_skips_the_lock_tap_when_the_lock_is_running(
    bot,
): ...  # rage tapped, lock not tapped
def test_entering_waits_for_the_lock_buff_to_end(
    bot,
): ...  # frozen clock: lock_shooting True then False => start button tapped after the wait; log once
def test_entering_wait_is_capped(
    bot,
): ...  # lock stays True => taps after _LOCK_DRAIN_MAX_SECONDS
def test_entering_does_not_wait_when_the_setting_is_off_or_the_state_is_unknown_or_stale(
    bot,
): ...
def test_status_shows_the_lock_line(): ...  # "Lock: shooting, target tid 2002", "Lock: idle, target tid none", "Lock: unknown, target tid none", last line
def test_wait_for_lock_end_default_and_toml(): ...  # True, TOML loads it
```

- [ ] **Step 2: Run to verify they fail.**

- [ ] **Step 3: Implement** the interfaces. Older tests keep meaning through the defaults.

- [ ] **Step 4: Run the changed and related files** from `src-tauri/`: `test_zobo_state.py test_zobo_decision.py test_zobo_reader.py test_zobo_watcher.py test_zobo_status.py test_zobo_settings.py test_zobo_templates.py test_zobo_hunt_flow.py test_artifact_adventure.py test_coc_patch_packages.py` and the quick_formation test file; show every pass count; ruff check/format on the CHANGED files only from the repo root, then `git status` to confirm no unrelated file changed.

- [ ] **Step 5: Read-only live timing** (no taps): on MuMu (127.0.0.1:5555) with the new reader print for 5 scans the duration and the number of device calls, outside a room (the game may be on the start screen). Report the numbers; the in-room timing is measured in Task 11.

- [ ] **Step 6: Commit** (only if asked).

### Task 11: Live acceptance

**Files:** none (a note in the plan's PR or the memory note).

- [ ] **Step 1: Ask the user before any live run that taps** (it enters rooms and shoots). With their go-ahead, from the pinball screen start `zobo_hunt` through the app (or `main_cli`) on MuMu and watch the log for at least 5 rooms.

- [ ] **Step 2: Check against the spec:** no shot and no buff before the top boss is in the room (compare log and screen); buffs pressed within about 3 s of the boss; the room left within about 3 s of the last top boss going away; rooms with no boss left at once; the arena logged is Vienzobo (or the fallback). Record the measured times and any locked-arena screen seen.

- [ ] **Step 3: Update the memory note `zobo-hunt-ram-findings`** with the measured times and the first-resolve cost, and report to the user the result and the `status` command for other machines.
