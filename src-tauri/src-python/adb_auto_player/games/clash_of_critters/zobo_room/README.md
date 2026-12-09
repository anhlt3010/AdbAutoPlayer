# zobo_room - read the Zobo Hunt room from the game's RAM

Reads which room of Săn Bắn Zobo the player is in and which units it holds, so the bot
can tell whether the top boss of the arena is there (stay and fight) or not (leave and
enter another room). Read only: it never writes to the game's memory and never taps.

## What it reads

With root (`su`) it reads `/proc/<pid>/mem` of `com.farlightgames.pgame.gp.vn` and walks
the Lua heap (the Lua state comes from the export `igame_getLuaState`, no hard-coded
offsets) to this path:

```text
_G.ed.TrapBattleController._model
    _dungeonID          arena number (int)
    _roomID             "30:627:8:5:2740" (the third part is the arena, here 8)
    _units[*]._unitTid  tid of every unit in the room

_G.ed.Mvc.AppFacade -> instanceMap['lua_core'].model.proxyMap['ed.PlayerAssetModel']
    .insideModel.insideMap[110008001].amount   bullet balance (int)
    .proxyMap['ed.PlayerModel']._uid           own player id (int)

_G.ed.TrapBattleController
    _isLockShooting     the Khóa Mục Tiêu buff is firing (bool)
    _model._players[<own uid>]._lockTargetID   uid of the aimed unit (0 = none)
```

`RoomState.lock_shooting` and `lock_target_tid` (the `_unitTid` of the aimed unit) come from
these. When the lock aims at a tid other than the top boss while fighting, the bot leaves
("lock left the top boss"); before a new room it waits for a running lock buff to end
(`zobo_hunt.wait_for_lock_end`, at most 20 s). If the own player id cannot be found,
`lock_target_tid` stays None and the rule does nothing (`Lock: ... target tid none`).

Units are read incrementally: the reader keeps `uid -> (table address, tid)` per game
process and decodes only new or moved uids; a scan used to decode 30-50 new tables in a room.

The bullet balance lets the bot count shots: a shot costs `1 x Magni` bullets with `Magni`
of arena 1..10 = 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000 (arena 8: 200). The bot leaves a room
after `zobo_hunt.max_shots_per_room` shots (default 6) while the top boss is still there. It is
"at least N shots": a scan takes a fraction of a second to a few seconds and the bot fires
3 to 6 shots per second, so the limit can be overshot by the shots of one scan. When the balance cannot be read the limit is off
(one warning per run) and the status shows `Bullets: unreadable`.

Boss tids are 2001..2008. The top boss of arena `n` is `2000 + min(n, 8)` (arenas 8, 9 and
10 all have 2008). A state counts as ready only when `_roomID` is set, the arena in it
equals `_dungeonID`, `1 <= arena <= 10` and the unit list is not empty.

## Fast scan, settled unit list, staleness

- **Persistent root shell** (`quick_formation/rootshell.py`, `make_shell`): one long-lived
  `adb shell` + `su` instead of one `adb shell su -c` process per call (0.17 s each, about a
  dozen calls per scan). The `su -c "..."` wrapper that `DeviceMemory` adds is stripped inside
  the session. If the session cannot start, is not root or does not answer `echo ok`,
  `make_shell` logs one warning and returns the per-call shell (nothing gets worse).
- **Known runs**: `DeviceMemory.clear_cache()` keeps the `(address, size)` runs read since the
  last call (`known_runs`, max 4096). The reader fetches the runs of its previous scan in a few
  batched calls (`prefetch_known`) before decoding; decoding still follows the pointers, so a
  moved table only costs a normal extra fetch. The runs are forgotten after any error or pid
  change.
- **`RoomState.read_at` is the scan start, `completed_at` its end**; "state too old" while
  fighting is measured from `finished_at()` (the end), entering still compares `read_at` with
  the entry time, **or** the state holds a room id other than the one of the room played
  before (`decide(previous_room_id=...)`, `decision.is_fresh`): that scan ran in the new room, so
  the scan in flight at room entry is not thrown away. The first room of a run has no previous
  id, so only the scan time counts there (a room id left in memory by an earlier game cannot be
  told from the new one).
- **Settled unit list**: the game fills `_units` over several seconds (18 -> 42 -> 48). A top
  boss in the list is fought at once; "no top boss" is declared only after the unit list was
  unchanged for `zobo_hunt.unit_settle_seconds` (2) or `zobo_hunt.boss_wait_max_seconds` (10)
  passed since the first fresh state. "Boss gone" while fighting stays immediate.
- **Transient errors**: one failed read (for example during a room change) is retried after
  0.3 s; only 3 failed reads in a row (`RoomWatcher.error_count`) make a room unreadable.

## Requirements and what is verified

- Root: `su -c "..."` must work in the emulator shell (other syntax: `TrapRoomReader(shell, su="su 0 sh -c")`).
- Verified game version: **0.53.1** (`VERIFIED_VERSIONS`), on MuMuPlayer, x86_64.
- NOT verified: other emulators (LDPlayer, BlueStacks, Nox...), devices with ARM native
  libraries (x86 layout assumed for the Lua structures), other game versions. An
  unverified version is still tried; a changed layout raises `UnsupportedBuild`.

## Check your setup (no tap)

Run it from the folder that contains `zobo_room/`, with the game open, inside a Zobo hunt
room if you can (plain Python is enough, no extra package):

```text
python -m zobo_room status --adb "C:\...\adb.exe" --serial 127.0.0.1:7555
```

Default serial is `127.0.0.1:7555` (`127.0.0.1:5555` is the same MuMu instance). It takes
about 25 s the first time (the game's Lua state is searched), a second or less later.
Example:

```text
Game: game 0.53.1 (verified), abi x86_64
Reader: OK
Arena: 8
Room: 30:627:8:5:2740
Top boss 2008: IN ROOM
Bosses in room: [2005, 2008]
Verdict: works
Bullets: 114241
```

| Verdict | Meaning and what to do |
| --- | --- |
| `works` | The room was read. Nothing to do. |
| `not in a room, enter one and run again` | The reader works but no room is open. Enter a Zobo hunt room and run again. |
| `cannot read` | See the `Reader: ERROR` line: `RootUnavailable` (enable root, check the `su` syntax), `GameNotRunning` (start the game), `UnsupportedBuild` (the game version changed the data layout, the bot cannot read rooms). The exit code is 1. |

Exit code is 0 for the first two verdicts. If you get `cannot read`, send the whole output
with your emulator and game version.
