# Clash of Critters: Săn Bắn Zobo, boss-only rooms (design)

Status: draft for approval. Date: 2026-12-05. Branch: `tatabot/phase1`.

## Intent and why

`zobo_hunt` today presses both buffs whenever their label is visible and holds the arena centre to shoot until the arena has not been seen for 60 s. Every shot costs coins (200x in Vienzobo). The player only wants to spend them in rooms that hold the **top boss of the arena**, and to leave a room as soon as that boss is gone. The room state is readable from the game's RAM (live checks of 2026-12-05, see the memory note `zobo-hunt-ram-findings`), so the bot can decide without looking at the screen.

## Behaviour

The player's own words, in order:

1. Prefer the arena **Vienzobo**; when it cannot be entered, enter the highest arena that can be entered.
2. After "Bắt Đầu Ngay", when the top boss of that arena is in the room, press "Cuồng Nộ" and "Khóa Mục Tiêu" at once if they are not already on.
3. Do not shoot while there is no boss. When the boss is gone (it died) and no other top boss is left in the room, leave at once with the X at the bottom of the screen. When the room state cannot be read, or no top boss is in the room, leave at once.
4. After leaving, enter a new room and repeat from 2.

Derived rules (my calls, not the player's):

- Top boss of a room = `2000 + min(_dungeonID, 8)` (matches the last boss of `ZoboList` in `config.TrapDungeonTable` for all 10 arenas: 2001..2008).
- A top boss counts as present when it is in `_model._units` with `_unitTid` equal to it, also when its `_spawnTime` is still in the future (units reach the client up to ~9 s before they spawn, so the bot never leaves between two bosses).
- `_dungeonID` is stale for the first reading after entering (a first poll read 4 when the room was arena 8, with `_roomID` still `None`). Trust a state only when `_roomID` is not `None`, the unit list is not empty and the arena in `_roomID` agrees with `_dungeonID`: `_roomID` has the form `30:627:<arena>:5:<n>` (seen `30:627:1:5:351`, `30:627:4:5:464`, `30:627:8:5:2740`, `30:627:8:5:3065`), its third part is the arena. A disagreement is "not ready yet", never a decision. The arena used for the top boss is the one in `_roomID`.
- Vienzobo is arena 8 (verified: the start screen titled Vienzobo gave rooms `30:627:8:...`). Arenas 9 and 10 exist in the config with the same `ZoboList` as 8 (bosses 2001..2008), so `min(arena, 8)` is exact for all 10; page order equals arena order.
- While a top boss is present the bot shoots (hold on the arena centre) and presses a buff whenever its label shows (label = ready, same rule as today).
- The 20 s wait at the start screen (so the player can change settings) stays for the first room of a run only; later rooms press "Bắt Đầu Ngay" at once.
- Unreadable RAM (no root, game build changed, reader crashed): leave the room at once. After 3 rooms in a row that could not be read, stop with an error log that tells how to give the shell root (the text of `deploy.py` for quick deploy). Never press buffs blind. There is no "old behaviour" switch: the blind hold-and-buff loop is removed, so a device without root can no longer use `zobo_hunt` (the player asked to leave when the boss cannot be read).
- Arena choice: an arena "can be entered" when its page shows "Bắt Đầu Ngay" (`zobo_hunt_start_button.png`). The game hides locked arenas of 200x and above (`TrapBattleConfig`/`HIDE_LOCKED_DUNGEON_MAGNI = 200`), so Vienzobo is either on the page list or not visible. Order: page with ">" to the page titled Vienzobo and enter it if its start button shows; otherwise go to the last page and, while its start button is missing, go back with "<" until one shows. If nothing shows a start button, stop with an error. A locked page of a lower arena may look different (not seen on this account): the builder checks it live; the rule stays "start button present".
- If the arena entered differs from the intended one, the bot does not retry: it uses the top boss of the arena in `_roomID` and logs the arena.
- Leaving: tap the X (`zobo_hunt_arena_close.png`) every 2 s, at most 5 times, until the start screen (`zobo_hunt_start_button.png`) shows; if it does not show, stop with an error log (this also ends a run stuck in a room that is neither readable nor leavable). A dialog on the X is handled by the common buttons; none was seen.
- Start of a run: the first "Bắt Đầu Ngay" is not pressed before the watcher produced its first state or its first error (the ~20 s first resolve then overlaps with the 20 s wait for the player), and the `room_ready_timeout_seconds` clock starts at the first state read after entering a room, never before the watcher is ready. A watcher with no state yet makes `decide` answer `WAIT`, not `LEAVE`, and does not count as an unreadable room.
- Lifecycle: one reader and one watcher per task process, built from that profile's own `self.device`; the thread is a daemon and is stopped and joined in a `finally` of the room loop, and a stopped task (the process is terminated) takes the thread with it.

## Goals, non-goals, anti-goals

Goals: spend coins only in rooms with the top boss; buffs on within about 3 s of the boss being in the room; leave within about 3 s of the last top boss going away; no gaps in shooting while a boss is present.

Non-goals: boss position on screen (only presence is needed); names of bosses (the game has none, ids only); other bosses than the top one; changing the other events.

Anti-goals (a failure even if it runs): shooting in a room with no top boss; pressing buffs without a top boss; staying in a room that is not readable; killing every Python process or touching the app's other tasks.

## Constraints

- Root shell is needed for the RAM read, as for quick deploy (`self.device.d.shell(cmd, encoding=None)` into `DeviceMemory`). Python 3.12 target, ruff rules of the repo, `time.monotonic()` instead of `time.time`.
- A full scan of the `ed` table costs ~20 s once; a unit-by-unit read costs 12-15 s per scan. The reader must use the batched read (all unit heads, then all node arrays, two `prefetch` calls): ~2.5 s per scan measured.
- The controller address (`ed.TrapBattleController`) stayed the same across two room entries in one game process; it is invalid after a game restart.
- Templates for new buttons are cut from real 1080x1920 captures (`adb-screenshot` skill); a patch zip carries only Python and templates, new settings appear in a profile after its settings are reset.

## Approaches considered

- **A. Synchronous read in the loop.** Each pass: read the room (~2.5 s), decide, shoot a short hold. Simple, easy to test, but no shooting for about half the time, so the boss lives longer.
- **B. Background reader thread (chosen by the player).** A thread polls the room state continuously and keeps the latest state; the main loop shoots without gaps and asks for the latest state before each decision. Cost: two threads call shell on the device, and tests are more involved. Fallback if `adbutils` shell calls from two threads turn out to be unsafe: A (a one-way door only for the reader's call site, the pure decision code is shared).
- **C. Screen based** (template or OCR of the boss). Rejected: the player asked for RAM, boss sprites vary per arena and are drawn small among many zobos.

## Design (approach B)

New module `games/clash_of_critters/zobo_room.py`:

- `RoomState` (frozen dataclass): `dungeon_id: int | None`, `room_id: str | None`, `unit_tids: tuple[int, ...]` (zeros dropped), `read_at: float` (monotonic).
- `top_boss_for(dungeon_id) -> int`, `RoomState.has_top_boss() -> bool`, `RoomState.is_ready() -> bool` (room set, units not empty): pure, no device.
- `TrapRoomReader(shell)`: attaches (`DeviceMemory`, `LuaState`), resolves and caches the controller address per game pid, `read() -> RoomState` with the batched unit read (tid key address discovered once from one unit). Raises the existing `quick_formation` errors (`UnsupportedBuild`, `GameNotRunning`) or `RuntimeError`.
- `RoomWatcher(reader)`: thread with `start()`, `stop()`, `latest() -> RoomState | None` and `last_error`; it polls back to back, and on an error keeps the error and retries with a pause. The ~20 s first resolve runs in the thread while the bot navigates to the event.
- `decide(state, now, phase) -> Action` pure function: `WAIT`, `LEAVE`, `FIGHT`, with the rules above (not ready within `room_ready_timeout_seconds` -> `LEAVE`; stale state older than `max_state_age_seconds` -> `LEAVE`; ready and top boss present -> `FIGHT`; was fighting and the top boss is gone -> `LEAVE`).

`main.py` (`ClashOfCritters`):

- `zobo_hunt` keeps `open_eyes`, the pinball step and the start of the event; `_run_zobo_hunt` becomes the room loop: start watcher, then repeat { pick arena, press "Bắt Đầu Ngay", wait for the arena X, `WAIT`/`FIGHT`/`LEAVE` loop, leave with the X (`zobo_hunt_arena_close.png`) and wait for the start screen }.
- Fight step: buffs whose label shows are tapped, then a short hold (`zobo_hunt.hold_seconds`, default 1) on the arena centre; the state is asked again before every step.
- Arena choice on the start screen: page with the ">" and "<" buttons (new templates for the arrows) until the title reads Vienzobo (new template of the title text, or OCR of the title strip), else go to the last page; the arena actually entered is confirmed from `_dungeonID` after the room is ready, and logged.
- Stop conditions: the player stops the task; neither the arena X nor the start button seen for `_ADVENTURE_IDLE_LIMIT_SECONDS` (as today); 3 unreadable rooms in a row.
- Logging: one line per room (arena, ready after N s, top boss yes/no, left after N s) and a summary of rooms entered, rooms with a boss, bosses seen.

Settings: new `ZoboHuntSettings` (`room_ready_timeout_seconds` default 8, `max_state_age_seconds` default 8, `hold_seconds` default 1) added to `Settings` and to `src-tauri/settings/ClashOfCritters.toml`; the models carry the Field titles and descriptions the UI renders.

Tests (only these files are run; each bug fix gets a regression test): pure tests of `top_boss_for`, `RoomState`, `decide`; reader tests against a fake memory built from a captured dump (as in `test_quick_formation.py`); flow tests of the room loop with a fake game and a fake watcher (leave when no boss, buffs once per ready label, leave after the boss goes, 3 unreadable rooms stop the run, first room waits for the player and later rooms do not); template tests for the new crops.

## Other machines and game versions

Everything above was measured on one setup only: MuMu Player (ABI x86_64, model SM-F936U), game APK 0.52.1 with Lua resources 0.53.1 (the newest `CombineLpakCatalog` file decides the version, as in `quick_formation`), root shell through `su -c`. It cannot be promised from here that another machine reads the same data. The design therefore makes a wrong read loud and safe instead of silent:

- The reader checks the shape it needs (`ed.TrapBattleController`, `_model`, `_units`, `_unitTid`, `_roomID`, `_dungeonID`, tables with the expected sizes) and raises `UnsupportedBuild` when something is missing or has another type. Nothing is written to the game, ever (read only).
- It reuses `detect_game_version` and logs the version, the emulator ABI and the result of the check once per run ("RAM reader OK, game 0.53.1"). `zobo_room.VERIFIED_VERSIONS` starts as `("0.53.1",)`; an unlisted version is still tried (as quick deploy does) and logged as unverified.
- The game updates its Lua without a new APK, so a field rename can break the reader on any machine at any time. The rule stays the same: an unreadable room is left at once, 3 in a row stop the run with a message that names the missing field and the game version, never a blind shooting loop.
- `libigame.so` is located by decoding ARM64 code (`igame_getLuaState`); a build or emulator where that fails (for example a native x86 library) raises `UnsupportedBuild`. Only MuMu has been tried; other emulators are unverified.
- A read-only command `python -m zobo_room status --adb <path> --serial <host:port>` (run from `games/clash_of_critters/`, like `quick_formation status`) prints the verdict without any tap: game version, whether the controller was found, the arena, the room and the boss ids in the room. Another player runs it once in a room to learn, before starting the bot, whether their setup works; it is also the acceptance check on a second machine.

## Shot limit per room (added 2026-12-05 after the user's request)

The user wants: after 6 shots with the top boss still alive, leave the room and enter a new one; the 6 is a setting. Time cannot count shots (Cuồng Nộ halves the interval, 0.33 s to 0.165 s), the bullet balance can.

- **Counter:** the player's bullet balance (`TrapBullet`, asset id 110008001), RAM path `_G.ed.Mvc.AppFacade` -> `instanceMap['lua_core']` (found through the parent classes `super`, `super1`, `__supers`, `Supers`) -> `.model.proxyMap['ed.PlayerAssetModel'].insideModel.insideMap[110008001].amount`. Nothing refunds bullets in a room (user's statement), so `shots = (balance at room entry - balance now) / cost per shot`, never below 0. Measured: 56 bullets lost in 18.8 s of Khóa Mục Tiêu in dungeon 1 (3 shots/s).
- **Cost per shot (user confirmed):** `BulletCost x Magni` with `BulletCost = 1` and `Magni` of arena 1..10 = 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000 (Vienzobo, arena 8: 200 bullets per shot).
- **Setting:** `zobo_hunt.max_shots_per_room`, default 6, bounds 1..1000.
- **Baseline:** the balance of the first state read in the room before the first FIGHT (the bot has not shot yet). No readable balance (other game version or layout) means the limit is off for that room, with ONE warning log per run; the room is never made unreadable by it.
- **Rule:** in the FIGHTING phase, when `shots >= max_shots_per_room` and the top boss is still in the room, the room ends with reason `"shot limit"` (had_boss true, unreadable false); the loop then leaves with the X and enters a new room as after any room. Checked before any buff press or hold in a pass.
- **Known imprecision:** a scan takes ~2.5 s and the bot fires ~3 shots/s (6 with Cuồng Nộ), so the limit can be overshot by up to the shots of one scan; the limit is "at least N shots", documented in the README and CLAUDE.md.
- **Status CLI** gets a last line `Bullets: <n>` or `Bullets: unreadable`, so another player can see whether their build exposes the balance.

## Verified already

Room model path, config tables, boss ids and scores, batched read speed (2.35-2.53 s per scan average over 60 scans), controller address stable across two rooms, units arriving up to ~9 s before spawn, "X" at (540, 1845) from a room returns to the event start screen, a new room visible in RAM within ~2.6 s of "Bắt Đầu Ngay", and the coin counter of the event screen (114,54K) unchanged after two entries.

## Left to the builder (verify live, mark as a call in the plan)

- What a locked or not-yet-affordable arena looks like on the start screen (only the 8 unlocked pages were seen, locked ones appear hidden), and how to tell "can be entered".
- Whether `adbutils` shell calls are safe from two threads (else fall back to A).
- The exact crops of the arrow and title templates, hold length, and thresholds.
- How to cut the ~20 s first resolve (find the `TrapBattleController` key by string pointer instead of decoding all of `ed`).
- Whether a confirm dialog can appear on the X (none was seen from Vienzobo).

## Fast scan and settled unit list

Live trace 2026-12-05: a warm RAM scan costs 11 adb calls x ~0.17 s (per-call process spawn + `su`), Python decode 0.05 s. The scan therefore uses one long-lived root shell (fallback: the per-call shell) and batches the pages of the previous scan into one call before decoding (decoding stays the normal code, so stale cached addresses cost time, never correctness).

- `RoomState.read_at` stays the scan start (freshness against room entry); staleness (`max_state_age_seconds`) is judged from the scan completion time.
- Option B (user): while entering, a top boss in the unit list is acted on at once; "no top boss" is declared only when the unit tid set has been unchanged for `unit_settle_seconds` (default 2) or `boss_wait_max_seconds` (default 10) passed since the first fresh state. This supersedes the earlier "leave at once when no boss is read" for the not-yet-settled window; a boss already gone while fighting still ends the room at once.
- A read error counts as unreadable only after 3 consecutive failures (transient `UnsupportedBuild` while a room is built is retried every 0.3 s).
- Leaving polls for the start button every 0.3 s instead of one blind 2 s sleep.
- Cost per shot verified in dungeon 2 (Magni 2): 58 shots over one lock buff = 116 bullets, every delta even, ~3 shots/s.

## Lock target and leftover buff

Measured 2026-12-05: the Khóa Mục Tiêu buff aims at the top boss first, then at lesser bosses/units once it is gone, and keeps firing (about 18.8 s) after leaving the room and in the next room.

- The own player's `_lockTargetID` (`_G.ed.TrapBattleController._model._players[uid]`) names the aimed unit; `RoomState.lock_target_tid` is its tid and `lock_shooting` is the controller's `_isLockShooting`.
- While fighting, a lock aimed at a tid other than the top boss ends the room ("lock left the top boss"); no target (0/None) never ends it.
- With `wait_for_lock_end` (default on) the bot does not press "Bắt Đầu Ngay" while a previous lock buff is still firing (at most 20 s), and a running lock buff is not pressed again in the next boss room.
- Units are read incrementally: tids are cached by (uid, table address) so a scan only decodes new units.
- The own player id is `ed.PlayerModel._uid` in the `proxyMap` of the `lua_core` model (the same walk as the bullet balance, read once per game pid; found 2026-12-05 by a read-only probe, value equal to the uid observed in `_players`). If it cannot be read, `lock_target_tid` stays None and the lock rule never fires.
